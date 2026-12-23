// A Merkle search tree. The tree for a set of keys has one canonical shape. So its root hash depends
// only on the keys and values it holds, never on the order they were written in. Two stores that
// hold the same records have the same root. `diff` finds what differs without reading what does not.
//
// Keys compare as UTF-8 bytes.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::OnceLock;

use crate::hash::{Hash, hash_of, key_level, write_hex};
use crate::text::{Text, escape_into};
use crate::{Error, Result};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Placed {
    pub offset_bytes: u64,
    pub size_bytes: u64,
    pub born_seq: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Pointer {
    pub hash: Hash,
    pub at: Placed,
}

/// A node on disk, or a node a transaction made, by its index in that transaction. New nodes are
/// hashed once, at commit, rather than on every put that rewrites them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ref {
    Stored(Pointer),
    New(usize),
}

#[derive(Clone, Copy, Debug)]
pub enum BlobRef {
    Stored(Pointer),
    /// A blob the transaction made, by its hash.
    New(Hash),
}

impl BlobRef {
    pub fn hash(&self) -> Hash {
        match self {
            BlobRef::Stored(pointer) => pointer.hash,
            BlobRef::New(hash) => *hash,
        }
    }
}

/// A value's hash is kept beside it, because every hash of its node needs it. The hash is worked out
/// once, when first asked for. So a node read only to look up or list its values never hashes them.
#[derive(Clone, Debug)]
pub enum Value {
    Inline(Text, OnceLock<Hash>),
    Blob(BlobRef),
}

impl Value {
    pub fn hash(&self) -> Hash {
        match self {
            Value::Inline(text, hash) => *hash.get_or_init(|| value_hash(text)),
            Value::Blob(blob) => blob.hash(),
        }
    }
}

pub fn value_hash(value: &str) -> Hash {
    hash_of(&[b"B ", value.as_bytes()])
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub key: Text,
    pub value: Value,
}

/// `children[i]` holds the keys between `entries[i - 1]` and `entries[i]`. So there is one more child
/// than entries.
#[derive(Clone, Debug)]
pub struct Node {
    pub level: u32,
    pub entries: Vec<Entry>,
    pub children: Vec<Option<Ref>>,
}

pub trait NodeIo {
    fn load(&mut self, node: Ref) -> Result<Arc<Node>>;
    /// Says what `node` holds of `key`. A store can answer this without decoding the whole node.
    fn probe(&mut self, node: Ref, key: &str) -> Result<Probe>;
    /// Returns `node`, loaded from `at`, for the caller to change into its replacement. A node the
    /// transaction made has no other parent and is replaced for good. So it is handed over rather
    /// than copied.
    fn edit(&mut self, at: Ref, node: Arc<Node>) -> Node;
    fn save(&mut self, node: Node) -> Ref;
}

/// Writes the text a node's hash covers: `<level> <child> (<key> <value> <child>)+`. A child is a
/// hash or `-`, a value is its hash, and keys are escaped. Each value is hashed once, on its own,
/// which keeps this text short. A node is hashed again whenever one of its records changes, and its
/// other values need not be read again. The text leaves out slot locations, so equal trees hash
/// equally in every file. `new_hash` gives the hash of a node the transaction made.
fn write_hashed_text(node: &Node, out: &mut Vec<u8>, new_hash: &dyn Fn(usize) -> Hash) {
    let write_child = |out: &mut Vec<u8>, child: &Option<Ref>| match child {
        None => out.push(b'-'),
        Some(Ref::Stored(pointer)) => write_hex(&pointer.hash, out),
        Some(Ref::New(index)) => write_hex(&new_hash(*index), out),
    };
    out.extend_from_slice(node.level.to_string().as_bytes());
    out.push(b' ');
    write_child(out, &node.children[0]);
    for (entry, child) in node.entries.iter().zip(&node.children[1..]) {
        out.push(b' ');
        escape_into(&entry.key, out);
        out.push(b' ');
        write_hex(&entry.value.hash(), out);
        out.push(b' ');
        write_child(out, child);
    }
}

pub fn node_hash(node: &Node, new_hash: &dyn Fn(usize) -> Hash) -> Hash {
    let mut text = Vec::with_capacity(256);
    write_hashed_text(node, &mut text, new_hash);
    hash_of(&[b"N ", &text])
}

/// A node read from disk has only stored refs.
pub fn stored_node_hash(node: &Node) -> Hash {
    node_hash(node, &|index| panic!("a stored node points at new node {index}"))
}

/// Counts the entries that sort before `key`. That count is the index of the gap `key` belongs in.
fn gap_index(entries: &[Entry], key: &str) -> usize {
    entries.partition_point(|entry| &*entry.key < key)
}

/// What a node holds of one key.
pub enum Probe {
    Found(Value),
    /// The node lacks the key. If the tree holds it, it is under this child.
    Below(Option<Ref>),
}

pub fn probe(node: &Node, key: &str) -> Probe {
    let i = gap_index(&node.entries, key);
    match node.entries.get(i).filter(|entry| &*entry.key == key) {
        Some(entry) => Probe::Found(entry.value.clone()),
        None => Probe::Below(node.children[i]),
    }
}

pub fn get(io: &mut impl NodeIo, tree: Option<Ref>, key: &str) -> Result<Option<Value>> {
    let mut current = tree;
    while let Some(node) = current {
        match io.probe(node, key)? {
            Probe::Found(value) => return Ok(Some(value)),
            Probe::Below(child) => current = child,
        }
    }
    Ok(None)
}

/// A walk over the entries with `lower <= key < upper`, in key order. A `None` bound is open. The
/// walk loads each node only when it reaches it, so a reader that stops early reads no further. The
/// tree must not be written to during the walk.
pub struct Cursor {
    /// What is left to visit, with the next item on top.
    pending: Vec<Pending>,
    lower: Option<Box<str>>,
    upper: Option<Box<str>>,
}

enum Pending {
    Tree(Ref),
    Entry(Entry),
}

impl Cursor {
    pub fn new(tree: Option<Ref>, lower: Option<&str>, upper: Option<&str>) -> Cursor {
        Cursor {
            pending: tree.into_iter().map(Pending::Tree).collect(),
            lower: lower.map(Into::into),
            upper: upper.map(Into::into),
        }
    }

    pub fn next(&mut self, io: &mut impl NodeIo) -> Result<Option<Entry>> {
        loop {
            let node = match self.pending.pop() {
                None => return Ok(None),
                Some(Pending::Entry(entry)) => {
                    if self.upper.as_deref().is_some_and(|upper| &*entry.key >= upper) {
                        self.pending.clear(); // everything left sorts after this entry
                        return Ok(None);
                    }
                    return Ok(Some(entry));
                }
                Some(Pending::Tree(node)) => io.load(node)?,
            };
            let lower = self.lower.as_deref();
            for i in (0..node.children.len()).rev() {
                let entry = node.entries.get(i); // every key in child i sorts below this one
                if let Some(entry) = entry
                    && lower.is_none_or(|lower| &*entry.key >= lower)
                {
                    self.pending.push(Pending::Entry(entry.clone()));
                }
                let child_below_range = matches!((lower, entry), (Some(lower), Some(entry)) if &*entry.key <= lower);
                if let (false, Some(child)) = (child_below_range, node.children[i]) {
                    self.pending.push(Pending::Tree(child));
                }
            }
        }
    }
}

/// A key whose value differs between two trees. `before` or `after` is `None` where that tree lacks
/// the key.
pub struct Difference {
    pub key: Text,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/// Which of the two trees `diff` is reading. The two trees may live in different stores.
#[derive(Clone, Copy)]
pub enum Side {
    Before,
    After,
}

enum Item {
    Tree(Pointer),
    Entry(Entry),
}

enum Front {
    Tree(Pointer),
    Key(Text),
    Done,
}

fn front(stack: &[Item]) -> Front {
    match stack.last() {
        None => Front::Done,
        Some(Item::Tree(pointer)) => Front::Tree(*pointer),
        Some(Item::Entry(entry)) => Front::Key(entry.key.clone()),
    }
}

/// Replaces the node on top of the stack with its contents, first child on top.
fn expand(stack: &mut Vec<Item>, node: &Node) {
    stack.pop();
    for i in (0..node.children.len()).rev() {
        if let Some(entry) = node.entries.get(i) {
            stack.push(Item::Entry(entry.clone()));
        }
        match node.children[i] {
            None => {}
            Some(Ref::Stored(child)) => stack.push(Item::Tree(child)),
            Some(Ref::New(_)) => unreachable!("stored nodes point only at stored nodes"),
        }
    }
}

fn pop_value(stack: &mut Vec<Item>) -> Value {
    match stack.pop() {
        Some(Item::Entry(entry)) => entry.value,
        _ => unreachable!("the front was an entry"),
    }
}

/// Gives `found` every key whose value differs between two stored trees, in key order. It stops when
/// `found` returns false, or when it comes to a node that `load` does not have. Returns whether it got
/// to the end.
///
/// Each side is a stack of what is left to compare. When both fronts are subtrees with the same hash,
/// both are dropped unread. This is why the cost follows the size of the difference, not the size of
/// the trees.
pub fn diff(
    load: &mut dyn FnMut(Side, Pointer) -> Result<Option<Arc<Node>>>,
    before: Option<Pointer>,
    after: Option<Pointer>,
    found: &mut dyn FnMut(Difference) -> bool,
) -> Result<bool> {
    let mut left: Vec<Item> = before.into_iter().map(Item::Tree).collect();
    let mut right: Vec<Item> = after.into_iter().map(Item::Tree).collect();
    loop {
        let difference = match (front(&left), front(&right)) {
            (Front::Done, Front::Done) => return Ok(true),
            (Front::Tree(a), Front::Tree(b)) => {
                if a.hash == b.hash {
                    left.pop();
                    right.pop();
                    continue;
                }
                let (Some(node_a), Some(node_b)) = (load(Side::Before, a)?, load(Side::After, b)?) else {
                    return Ok(false);
                };
                // Open the taller subtree. At equal levels open both, so their children line up.
                if node_a.level >= node_b.level {
                    expand(&mut left, &node_a);
                }
                if node_b.level >= node_a.level {
                    expand(&mut right, &node_b);
                }
                continue;
            }
            (Front::Tree(a), _) => {
                let Some(node) = load(Side::Before, a)? else { return Ok(false) };
                expand(&mut left, &node);
                continue;
            }
            (_, Front::Tree(b)) => {
                let Some(node) = load(Side::After, b)? else { return Ok(false) };
                expand(&mut right, &node);
                continue;
            }
            (Front::Key(key), Front::Key(other)) if key == other => {
                let (before, after) = (pop_value(&mut left), pop_value(&mut right));
                if before.hash() == after.hash() {
                    continue;
                }
                Difference {
                    key,
                    before: Some(before),
                    after: Some(after),
                }
            }
            // The smaller key is in one tree only, because the other tree's front is already past it.
            (Front::Key(key), Front::Key(other)) if *key > *other => Difference {
                key: other,
                before: None,
                after: Some(pop_value(&mut right)),
            },
            (Front::Key(key), _) => Difference {
                key,
                before: Some(pop_value(&mut left)),
                after: None,
            },
            (Front::Done, Front::Key(key)) => Difference {
                key,
                before: None,
                after: Some(pop_value(&mut right)),
            },
        };
        if !found(difference) {
            return Ok(false);
        }
    }
}

// ---- comparing with a tree that is somewhere else (see sync.rs) ----

/// Where a node of another copy's tree is: nowhere in this file.
const ELSEWHERE: Placed = Placed {
    offset_bytes: 0,
    size_bytes: 0,
    born_seq: 0,
};

/// A node in the form another copy needs to compare trees: the text its hash covers. Values appear
/// only as their hashes. So a node's summary is short, however large its records are.
pub fn summary(node: &Node) -> String {
    let mut text = Vec::with_capacity(256);
    write_hashed_text(node, &mut text, &|index| panic!("a stored node points at new node {index}"));
    String::from_utf8(text).expect("keys are UTF-8 and the rest is ASCII")
}

/// Parses a summary into the hash of the node it describes, and the node. In the node, each value
/// stands for its hash and each child for a node elsewhere. `None` for text that `summary` could not
/// have written.
pub fn parse_summary(text: &str) -> Option<(Hash, Node)> {
    let child = |word: &str| -> Option<Option<Ref>> {
        if word == "-" {
            return Some(None);
        }
        let hash = crate::hash::parse_hex(word.as_bytes())?;
        Some(Some(Ref::Stored(elsewhere(hash))))
    };
    let mut words = text.split(' ');
    let level = words.next()?.parse().ok()?;
    let mut node = Node {
        level,
        entries: Vec::new(),
        children: vec![child(words.next()?)?],
    };
    while let Some(key) = words.next() {
        let key = crate::text::unescape(key)?;
        let value = crate::hash::parse_hex(words.next()?.as_bytes())?;
        node.entries.push(Entry {
            key: key.as_str().into(),
            value: Value::Blob(BlobRef::New(value)),
        });
        node.children.push(child(words.next()?)?);
    }
    let sorted = node.entries.windows(2).all(|pair| *pair[0].key < *pair[1].key);
    let hash = hash_of(&[b"N ", text.as_bytes()]);
    // Accept only the one spelling of each node, so that its text and its hash name each other.
    (!node.entries.is_empty() && sorted && stored_node_hash(&node) == hash).then_some((hash, node))
}

/// Maps every node of a stored tree by hash. Each node names its children. So the nodes at the
/// bottom, which are most of them, are found without being read.
pub fn node_pointers(load: &mut dyn FnMut(Pointer) -> Result<Arc<Node>>, root: Option<Pointer>) -> Result<HashMap<Hash, Pointer>> {
    let mut found: HashMap<Hash, Pointer> = root.iter().map(|root| (root.hash, *root)).collect();
    let mut stack: Vec<Pointer> = root.into_iter().collect();
    while let Some(pointer) = stack.pop() {
        let node = load(pointer)?;
        for child in node.children.iter().flatten() {
            let Ref::Stored(child) = child else {
                unreachable!("stored nodes point only at stored nodes")
            };
            found.insert(child.hash, *child);
            // A level-1 node's children are level 0 and have no children of their own. So they need
            // not be loaded.
            if node.level > 1 {
                stack.push(*child);
            }
        }
    }
    Ok(found)
}

/// A pointer to the root of another copy's tree, for `diff`.
pub fn elsewhere(hash: Hash) -> Pointer {
    Pointer { hash, at: ELSEWHERE }
}

/// Lists up to `limit` nodes of another copy's tree, in key order, that are neither held here
/// (`local`, from `node_pointers`) nor `fetched` from the other copy yet. It lists the nodes at the
/// bottom only once it knows all those above them. So the nodes at the bottom are listed from the
/// first key on, with none left out between them. Also returns whether it knows all those above.
///
/// It drops the nodes from `fetched` that are no longer in the other tree, or are now held here.
///
/// A tree holds each key once, so no two of its nodes are the same. Summaries that name one node
/// twice are refused. They do not form a tree, and walking them might never end.
pub fn missing(
    root: Hash,
    local: &HashMap<Hash, Pointer>,
    fetched: &mut HashMap<Hash, Arc<Node>>,
    limit: usize,
) -> Result<(Vec<Hash>, bool)> {
    let (mut above, mut bottom) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    let mut stack = vec![(root, false)];
    while let Some((hash, at_bottom)) = stack.pop() {
        if !seen.insert(hash) {
            return Err(Error::Invalid(format!(
                "the other copy's tree holds node {} twice",
                crate::hash::hex(&hash)
            )));
        }
        if local.contains_key(&hash) {
            continue; // held here, and so is everything under it
        }
        let Some(node) = fetched.get(&hash) else {
            if at_bottom { &mut bottom } else { &mut above }.push(hash);
            continue;
        };
        stack.extend(node.children.iter().rev().flatten().map(|child| match child {
            Ref::Stored(child) => (child.hash, node.level == 1),
            Ref::New(_) => unreachable!("a summary names its children by hash"),
        }));
    }
    fetched.retain(|hash, _| seen.contains(hash) && !local.contains_key(hash));
    let all_above_known = above.is_empty();
    let mut missing = if all_above_known { bottom } else { above };
    missing.truncate(limit);
    Ok((missing, all_above_known))
}

// ---- writes: each returns the new tree's root and saves only the nodes it changed ----
//
// Each operation loads nodes on its way down, then edits and saves them on its way back up. Nothing
// is loaded after the first edit, so a failed load leaves the tree as it was.

pub fn put(io: &mut impl NodeIo, tree: Option<Ref>, key: Text, value: Value) -> Result<Ref> {
    let level = key_level(&key);
    put_at(io, tree, key, level, value)
}

/// `put` for a key whose level is already known. The key is hashed once, not at each node on the
/// way down.
fn put_at(io: &mut impl NodeIo, tree: Option<Ref>, key: Text, level: u32, value: Value) -> Result<Ref> {
    let Some(tree_ref) = tree else {
        return Ok(io.save(Node {
            level,
            entries: vec![Entry { key, value }],
            children: vec![None, None],
        }));
    };
    let node = io.load(tree_ref)?;
    if level > node.level {
        drop(node); // so that split can edit it rather than copy it
        // The new key outranks this whole subtree, so it becomes the parent of the subtree's two halves.
        let (left, right) = split(io, tree, &key)?;
        return Ok(io.save(Node {
            level,
            entries: vec![Entry { key, value }],
            children: vec![left, right],
        }));
    }
    let i = gap_index(&node.entries, &key);
    if level < node.level {
        let child = put_at(io, node.children[i], key, level, value)?;
        let mut updated = io.edit(tree_ref, node);
        updated.children[i] = Some(child);
        return Ok(io.save(updated));
    }
    if node.entries.get(i).is_some_and(|entry| entry.key == key) {
        let mut updated = io.edit(tree_ref, node);
        updated.entries[i] = Entry { key, value };
        return Ok(io.save(updated));
    }
    // Same level, new key. The key lands between two entries and cuts the child in that gap in two.
    let (left, right) = split(io, node.children[i], &key)?;
    let mut updated = io.edit(tree_ref, node);
    updated.entries.insert(i, Entry { key, value });
    updated.children.splice(i..=i, [left, right]);
    Ok(io.save(updated))
}

pub fn remove(io: &mut impl NodeIo, tree: Option<Ref>, key: &str) -> Result<Option<Ref>> {
    let Some(tree_ref) = tree else { return Ok(None) };
    let node = io.load(tree_ref)?;
    let i = gap_index(&node.entries, key);

    if node.entries.get(i).is_some_and(|entry| &*entry.key == key) {
        // The gaps on either side of the removed key become one, so their subtrees are joined.
        let joined = join(io, node.children[i], node.children[i + 1])?;
        let mut updated = io.edit(tree_ref, node);
        if updated.entries.len() == 1 {
            return Ok(joined);
        }
        updated.entries.remove(i);
        updated.children.splice(i..=i + 1, [joined]);
        return Ok(Some(io.save(updated)));
    }

    let child = node.children[i];
    let updated_child = remove(io, child, key)?;
    if updated_child == child {
        return Ok(tree);
    }
    let mut updated = io.edit(tree_ref, node);
    updated.children[i] = updated_child;
    Ok(Some(io.save(updated)))
}

/// Splits a tree into the trees of the keys below and above `key`. `key` must not be in the tree.
fn split(io: &mut impl NodeIo, tree: Option<Ref>, key: &str) -> Result<(Option<Ref>, Option<Ref>)> {
    let Some(tree_ref) = tree else { return Ok((None, None)) };
    let node = io.load(tree_ref)?;
    let i = gap_index(&node.entries, key);
    let (left, right) = split(io, node.children[i], key)?;
    let mut node = io.edit(tree_ref, node);
    let right_entries = node.entries.split_off(i);
    let mut right_children = vec![right];
    right_children.extend(node.children.drain(i + 1..));
    node.children[i] = left;
    // A half with no keys at this level is not a node of its own. Its subtree stands in for it.
    let level = node.level;
    let left = if node.entries.is_empty() { left } else { Some(io.save(node)) };
    let right = if right_entries.is_empty() {
        right
    } else {
        Some(io.save(Node {
            level,
            entries: right_entries,
            children: right_children,
        }))
    };
    Ok((left, right))
}

/// Joins two trees into one that holds the keys of both. Every key in `a` must sort before every
/// key in `b`.
fn join(io: &mut impl NodeIo, a: Option<Ref>, b: Option<Ref>) -> Result<Option<Ref>> {
    let (Some(a_ref), Some(b_ref)) = (a, b) else { return Ok(a.or(b)) };
    let left = io.load(a_ref)?;
    let right = io.load(b_ref)?;
    let left_last = left.children.len() - 1;

    if left.level > right.level {
        drop(right); // so that the join below can edit it rather than copy it
        let last = join(io, left.children[left_last], b)?;
        let mut updated = io.edit(a_ref, left);
        updated.children[left_last] = last;
        return Ok(Some(io.save(updated)));
    }
    if left.level < right.level {
        drop(left);
        let first = join(io, a, right.children[0])?;
        let mut updated = io.edit(b_ref, right);
        updated.children[0] = first;
        return Ok(Some(io.save(updated)));
    }
    let middle = join(io, left.children[left_last], right.children[0])?;
    let mut joined = io.edit(a_ref, left);
    let right = io.edit(b_ref, right);
    joined.children[left_last] = middle;
    joined.entries.extend(right.entries);
    joined.children.extend(right.children.into_iter().skip(1));
    Ok(Some(io.save(joined)))
}
