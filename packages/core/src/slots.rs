// The tree's storage. It is one file of slots. Slots are reused, never compacted, and never read
// whole, because every pointer says where its target lives. slot_format.rs gives the byte layout.
//
//   header, meta      the meta slots, written in turn: <seq> <root> <free list> <end>
//   header, meta      the second copy, 16 KB in, so one bad page write can spoil only one meta
//   slots             each a node (N), a value too large to sit in its node (B), or the free list (F)
//
// A pointer holds three things: the hash of its target, the byte range of the slot that holds the
// target, and the commit that wrote that slot. Nodes point at children and blobs this way. The meta
// points at the root and the free list this way. A node's hash leaves out these locations, so the
// same records give the same root hash in every file. Opening reads the header, the two metas,
// their free lists and the root. A lookup reads the slots on its path.
//
// The first time an open store reads a slot, it hashes the contents and checks them against the
// pointer. Hashing is most of the cost of reading a slot. So when the cache has dropped a slot, a
// later read of the same pointer checks only that the slot still names that hash. Damage that
// reaches a slot after its first read is found by `verify`, which always hashes, or by the next
// store to open the file.
//
// Slots are copied on write. A commit writes new slots for the nodes it changed. The slots of the
// nodes they replace go to the free list, tagged with the commit that replaced them. A slot born in
// commit b and replaced in commit k is in the trees of commits b to k - 1 and no others. A crash
// may need either meta, so a slot is reusable only once neither meta on disk can reach it. That
// holds when each meta's commit is k or later. That is all the bookkeeping. There are no reference
// counts.
//
// The free list, in an F slot:
//   ready      slots reusable now, by size
//   replaced   per commit, the slots it replaced. Reusable as above.
//   retired    per commit, that commit's own free list. Reusable once no meta on disk is that commit.
//
// A commit, in this order:
//   1. write the new slots and free list, into ready slots or at the end. Neither meta on disk
//      can reach any of these.
//   2. sync, so all of it is on disk before any meta points at it
//   3. write the meta over the older of the two metas
// Opening uses the newest meta whose root and free list are intact. It then cuts the file to that
// meta's end.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::file::File;
use crate::hash::{Hash, hex};
use crate::mst::{self, BlobRef, Node, NodeIo, Placed, Pointer, Ref, Value, value_hash};
use crate::text::Text;
use crate::{Error, Result, slot_format};

const DEFAULT_CACHE_SIZE: usize = 10_000;
/// Larger values get a blob slot of their own, so a node stays small enough to rewrite cheaply.
const INLINE_VALUE_MAX_BYTES: usize = 512;

#[derive(Clone, Copy, Debug)]
pub struct Meta {
    pub seq: u64,
    pub root: Option<Pointer>,
    pub free: Option<Pointer>,
    pub end_bytes: u64,
}

#[derive(Debug)]
pub struct Batch {
    pub seq: u64,
    pub slots: Vec<Placed>,
}

#[derive(Default, Debug)]
pub struct FreeLists {
    /// Offsets of reusable slots, by size.
    pub ready: BTreeMap<u64, Vec<u64>>,
    pub replaced: Vec<Batch>,
    pub retired: Vec<Batch>,
}

pub fn add_ready(free: &mut FreeLists, offset_bytes: u64, size_bytes: u64) {
    free.ready.entry(size_bytes).or_default().push(offset_bytes);
}

pub enum Content<'a> {
    Node(Hash, &'a Node),
    Blob(Hash, &'a str),
    Free(Hash, &'a FreeLists),
}

impl Content<'_> {
    pub fn kind(&self) -> u8 {
        match self {
            Content::Node(..) => b'N',
            Content::Blob(..) => b'B',
            Content::Free(..) => b'F',
        }
    }
    pub fn hash(&self) -> &Hash {
        match self {
            Content::Node(hash, _) | Content::Blob(hash, _) | Content::Free(hash, _) => hash,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Check {
    /// The slot's contents hash to the hash that the slot names.
    Contents,
    /// The slot names a hash and its contents are well formed. Use it for a slot whose contents
    /// were hashed earlier.
    Name,
}

pub enum Stored {
    Node(Hash, Node),
    Blob(Hash, Text),
    Free(Hash, FreeLists),
}

const META_BYTES: u64 = slot_format::META_BYTES as u64;
/// Each meta has its own page of the file. The page is the largest common page size (Apple
/// silicon's). A torn or misplaced write spoils one page, so it spoils at most one meta.
const META_PAGE_BYTES: u64 = 16 * 1024;
/// Where the two metas' pages start. Each page holds the header, then its meta.
const META_PAGES_BYTES: [u64; 2] = [0, META_PAGE_BYTES];
const HEAP_START_BYTES: u64 = 2 * META_PAGE_BYTES;

/// Slot sizes step up by about √2 (64, 96, 144, 192, 272, …). So content wastes under a third of
/// its slot, and a freed slot fits whatever next needs that size.
pub fn slot_size_for(content_bytes: u64) -> u64 {
    let mut size = 64;
    let mut step = 1;
    while size < content_bytes {
        size = (64.0 * std::f64::consts::SQRT_2.powf(f64::from(step)) / 16.0).ceil() as u64 * 16;
        step += 1;
    }
    size
}

/// Reads the bytes at `offset_bytes`. It returns fewer bytes if the file ends first.
fn read_at(file: &File, offset_bytes: u64, length_bytes: u64) -> Result<Vec<u8>> {
    let mut bytes = vec![0; length_bytes as usize];
    let read = file.read_at(&mut bytes, offset_bytes)?;
    bytes.truncate(read);
    Ok(bytes)
}

/// Reads the slot that `pointer` points at, and checks that it holds what `pointer` names, as far
/// as `check` asks. The slot is read into one buffer. The keys and values it returns share that
/// buffer.
fn read_slot(file: &File, pointer: &Pointer, kind: &str, check: Check) -> Result<Stored> {
    let mut bytes: Arc<[u8]> = std::iter::repeat_n(0, pointer.at.size_bytes as usize).collect();
    let buffer = Arc::get_mut(&mut bytes).expect("nothing else holds the new buffer");
    let read = file.read_at(buffer, pointer.at.offset_bytes)?;
    let stored = if read as u64 == pointer.at.size_bytes {
        slot_format::decode_slot(&bytes, check)
    } else {
        None
    };
    let matches = match &stored {
        Some(Stored::Node(hash, _)) => kind == "N" && *hash == pointer.hash,
        Some(Stored::Blob(hash, _)) => kind == "B" && *hash == pointer.hash,
        Some(Stored::Free(hash, _)) => kind == "F" && *hash == pointer.hash,
        None => false,
    };
    match stored {
        Some(stored) if matches => Ok(stored),
        _ => Err(Error::Damaged(format!(
            "{} byte {}: the slot does not hold {kind} {}. The file is damaged, or a transaction read a slot that later commits reused.",
            file.name(),
            pointer.at.offset_bytes,
            hex(&pointer.hash),
        ))),
    }
}

fn read_free(file: &File, pointer: Option<&Pointer>) -> Result<FreeLists> {
    let Some(pointer) = pointer else {
        return Ok(FreeLists::default());
    };
    match read_slot(file, pointer, "F", Check::Contents)? {
        Stored::Free(_, free) => Ok(free),
        _ => unreachable!("read_slot checked the kind"),
    }
}

/// Finds the newest meta whose root and free list are intact. Returns both metas, that meta, and
/// the free list it points at.
fn newest_intact_commit(file: &File, file_bytes: u64) -> Result<([Option<Meta>; 2], Meta, FreeLists)> {
    let header = slot_format::HEADER;
    let mut metas = [None, None];
    let mut headers = 0;
    for (meta, page_bytes) in metas.iter_mut().zip(META_PAGES_BYTES) {
        let page = read_at(file, page_bytes, header.len() as u64 + META_BYTES)?;
        if let Some(slot) = page.strip_prefix(header) {
            headers += 1;
            *meta = slot_format::decode_meta(slot);
        }
    }
    if headers == 0 {
        let expected = String::from_utf8_lossy(header);
        return Err(Error::Damaged(format!(
            "{} holds the header {:?} at neither place it belongs",
            file.name(),
            expected.trim()
        )));
    }
    let mut candidates: Vec<Meta> = metas.iter().flatten().copied().collect();
    candidates.sort_by_key(|meta| std::cmp::Reverse(meta.seq));
    let mut last_problem = String::from("neither meta slot holds a meta");
    for meta in candidates {
        let intact = (|| {
            if meta.end_bytes > file_bytes {
                return Err(Error::Damaged(format!(
                    "meta {} ends at byte {}, past the file's end",
                    meta.seq, meta.end_bytes
                )));
            }
            let free = read_free(file, meta.free.as_ref())?;
            if let Some(root) = &meta.root {
                read_slot(file, root, "N", Check::Contents)?;
            }
            Ok(free)
        })();
        match intact {
            Ok(free) => return Ok((metas, meta, free)),
            Err(Error::Damaged(problem)) => last_problem = problem,
            Err(error) => return Err(error),
        }
    }
    Err(Error::Damaged(format!(
        "{}: no meta slot points at an intact commit ({last_problem})",
        file.name()
    )))
}

#[derive(Clone)]
enum Cached {
    Node(Arc<Node>),
    Blob(Text),
}

/// Keeps at most `capacity` entries. When full, it drops the least recently used entries until three
/// quarters remain. So the cost of finding them is paid once per quarter of `capacity` inserts.
struct Cache {
    capacity: usize,
    clock: u64,
    entries: HashMap<Pointer, (Cached, u64)>,
}

impl Cache {
    fn get(&mut self, pointer: &Pointer) -> Option<Cached> {
        self.clock += 1;
        let (cached, used_at) = self.entries.get_mut(pointer)?;
        *used_at = self.clock;
        Some(cached.clone())
    }
    fn insert(&mut self, pointer: Pointer, cached: Cached) {
        self.clock += 1;
        self.entries.insert(pointer, (cached, self.clock));
        if self.entries.len() <= self.capacity {
            return;
        }
        let mut used: Vec<u64> = self.entries.values().map(|(_, used_at)| *used_at).collect();
        let dropped = used.len() - self.capacity * 3 / 4;
        let (_, &mut oldest_kept, _) = used.select_nth_unstable(dropped);
        self.entries.retain(|_, (_, used_at)| *used_at >= oldest_kept);
    }
}

/// A key whose value differs between two trees. A value is `None` where that tree lacks the key.
#[derive(Debug, PartialEq, Eq)]
pub struct Difference {
    pub key: Text,
    pub before: Option<Text>,
    pub after: Option<Text>,
}

pub struct SlotStore {
    file: File,
    current: Meta,
    /// The commit of the meta in the other slot, if it is the commit before `current`. A crash
    /// during the next commit may fall back to either meta.
    previous: Option<u64>,
    /// Where the next slot goes if it is not taken from `ready`. During a commit, this is ahead of
    /// `current.end_bytes`.
    end_bytes: u64,
    free: FreeLists,
    /// Slot writes of the commit in progress. They are made in one pass before the commit syncs.
    pending: Vec<(u64, Vec<u8>)>,
    cache: Cache,
    /// The slots whose contents this store has hashed and found to match, so a later read need not
    /// hash them again. A slot leaves this set when it is replaced or written anew.
    checked: HashSet<Pointer>,
    /// Why a commit failed. After a failure, the free list and `end_bytes` no longer match the
    /// file. So every later commit is refused until the file is reopened.
    failure: Option<String>,
    /// Set once `close` has run, so that dropping the store does not sync a second time.
    closed: bool,
}

impl Drop for SlotStore {
    /// Syncs, as `close` does, so that a store dropped without `close` does not leave its last
    /// commit open to power loss. A failure cannot be reported from here, and is ignored.
    fn drop(&mut self) {
        if !self.closed && self.failure.is_none() {
            let _ = self.file.sync();
        }
    }
}

impl SlotStore {
    /// Opens the store in the file at `path`, creating it if there is none.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<SlotStore> {
        SlotStore::open_file(File::open(path)?)
    }

    /// Opens the store in `file`. An empty file becomes an empty store.
    pub fn open_file(file: File) -> Result<SlotStore> {
        if file.len_bytes()? == 0 {
            let empty = Meta {
                seq: 0,
                root: None,
                free: None,
                end_bytes: HEAP_START_BYTES,
            };
            let mut first = slot_format::HEADER.to_vec();
            first.extend(slot_format::encode_meta(&empty)?);
            file.write_all_at(&first, META_PAGES_BYTES[0])?;
            file.write_all_at(slot_format::HEADER, META_PAGES_BYTES[1])?;
            // The rest of both pages reads as zeros, including the second meta. Zeros mean no meta.
            file.set_len(HEAP_START_BYTES)?;
        }
        let file_bytes = file.len_bytes()?;
        let (metas, current, free) = newest_intact_commit(&file, file_bytes)?;
        // The previous commit counts as a crash fallback only if its free list can be read.
        let previous = metas
            .iter()
            .flatten()
            .find(|meta| meta.seq + 1 == current.seq && read_free(&file, meta.free.as_ref()).is_ok())
            .map(|meta| meta.seq);
        // Drop slots that a crash left past the end. The sync below then makes the rest
        // power-safe, including the last commit.
        if file_bytes > current.end_bytes {
            file.set_len(current.end_bytes)?;
        }
        file.sync()?;
        Ok(SlotStore {
            file,
            current,
            previous,
            end_bytes: current.end_bytes,
            free,
            pending: Vec::new(),
            cache: Cache {
                capacity: DEFAULT_CACHE_SIZE,
                clock: 0,
                entries: HashMap::new(),
            },
            checked: HashSet::new(),
            failure: None,
            closed: false,
        })
    }

    pub fn root(&self) -> Option<Hash> {
        self.current.root.map(|root| root.hash)
    }

    pub fn begin(&mut self) -> Transaction<'_> {
        let root = self.current.root.map(Ref::Stored);
        Transaction {
            store: self,
            root,
            nodes: Vec::new(),
            blobs: HashMap::new(),
        }
    }

    /// Continues a transaction where `suspend` left it. It fails if the store has committed since,
    /// because that commit may have reused slots that the transaction's tree is built on.
    pub fn resume(&mut self, suspended: Suspended) -> Result<Transaction<'_>> {
        if suspended.base_seq != self.current.seq {
            return Err(Error::Invalid(
                "the store has committed since this transaction was suspended; start it again".into(),
            ));
        }
        let Suspended { root, nodes, blobs, .. } = suspended;
        Ok(Transaction {
            store: self,
            root,
            nodes,
            blobs,
        })
    }

    /// Every key whose value differs between this store's tree (`before`) and `other`'s tree
    /// (`after`), in key order. It skips subtrees that the two stores share without reading them.
    pub fn diff_to(&mut self, other: &mut SlotStore) -> Result<Vec<Difference>> {
        let (before, after) = (self.current.root, other.current.root);
        let differences = mst::diff(
            &mut |side, pointer| match side {
                mst::Side::Before => self.load_node(&pointer),
                mst::Side::After => other.load_node(&pointer),
            },
            before,
            after,
        )?;
        differences
            .into_iter()
            .map(|difference| {
                Ok(Difference {
                    key: difference.key,
                    before: difference.before.map(|value| self.stored_value(&value)).transpose()?,
                    after: difference.after.map(|value| other.stored_value(&value)).transpose()?,
                })
            })
            .collect()
    }

    pub fn size_bytes(&self) -> Result<u64> {
        self.file.len_bytes()
    }

    /// The whole file as it is now. These bytes open as this store.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        read_at(&self.file, 0, self.file.len_bytes()?)
    }

    /// Every node of the tree, by hash. It reads the nodes that have children, about one in thirty.
    pub fn node_pointers(&mut self) -> Result<HashMap<Hash, Pointer>> {
        let root = self.current.root;
        mst::node_pointers(&mut |pointer| self.load_node(&pointer), root)
    }

    /// The node at `pointer`, in the form another copy needs to compare trees. See `mst::summary`.
    pub fn summary(&mut self, pointer: &Pointer) -> Result<String> {
        Ok(mst::summary(&*self.load_node(pointer)?))
    }

    /// Every key whose value differs between this store's tree (`before`) and another copy's tree
    /// (`after`), whose root is `remote_root`. `fetched` holds the other tree's nodes as the other
    /// copy sent them. `local` holds this tree's nodes by hash, from `node_pointers`. A node of the
    /// other tree that is not in `fetched` must be in `local`, and is read here. The values of
    /// `after` are only hashes.
    pub fn diff_remote(
        &mut self,
        local: &HashMap<Hash, Pointer>,
        remote_root: Option<Hash>,
        fetched: &HashMap<Hash, Arc<Node>>,
    ) -> Result<Vec<mst::Difference>> {
        let before = self.current.root;
        mst::diff(
            &mut |side, pointer| match side {
                mst::Side::Before => self.load_node(&pointer),
                mst::Side::After => match (fetched.get(&pointer.hash), local.get(&pointer.hash)) {
                    (Some(node), _) => Ok(node.clone()),
                    (None, Some(here)) => self.load_node(here),
                    (None, None) => Err(Error::Invalid(format!(
                        "node {} of the other copy's tree was neither sent nor held here",
                        hex(&pointer.hash)
                    ))),
                },
            },
            before,
            remote_root.map(mst::elsewhere),
        )
    }

    /// Reads and hashes every slot that the current commit reaches. Other reads check only the
    /// slots on their path, and each slot only the first time. So this is what finds damage
    /// anywhere else.
    pub fn verify(&self) -> Result<()> {
        if let Some(free) = &self.current.free {
            read_slot(&self.file, free, "F", Check::Contents)?;
        }
        let mut stack: Vec<Pointer> = self.current.root.into_iter().collect();
        while let Some(pointer) = stack.pop() {
            let Stored::Node(_, node) = read_slot(&self.file, &pointer, "N", Check::Contents)? else {
                unreachable!("read_slot checked the kind")
            };
            stack.extend(node.children.iter().flatten().map(|child| match child {
                Ref::Stored(child) => *child,
                Ref::New(_) => unreachable!("stored nodes point only at stored nodes"),
            }));
            for entry in &node.entries {
                if let Value::Blob(BlobRef::Stored(blob)) = entry.value {
                    read_slot(&self.file, &blob, "B", Check::Contents)?;
                }
            }
        }
        Ok(())
    }

    fn stored_value(&mut self, value: &Value) -> Result<Text> {
        match value {
            Value::Inline(text, _) => Ok(text.clone()),
            Value::Blob(BlobRef::Stored(pointer)) => self.load_blob(pointer),
            Value::Blob(BlobRef::New(_)) => unreachable!("stored nodes point only at stored blobs"),
        }
    }

    pub fn close(mut self) -> Result<()> {
        self.closed = true;
        if self.failure.is_none() {
            self.file.sync()?; // so the last commit survives power loss too
        }
        Ok(())
    }

    /// Reads a slot, hashing its contents only if this store has not done so before.
    fn read_checked_once(&mut self, pointer: &Pointer, kind: &str) -> Result<Stored> {
        if self.checked.contains(pointer) {
            return read_slot(&self.file, pointer, kind, Check::Name);
        }
        let stored = read_slot(&self.file, pointer, kind, Check::Contents)?;
        self.checked.insert(*pointer);
        Ok(stored)
    }

    fn load_node(&mut self, pointer: &Pointer) -> Result<Arc<Node>> {
        if let Some(Cached::Node(node)) = self.cache.get(pointer) {
            return Ok(node);
        }
        let Stored::Node(_, node) = self.read_checked_once(pointer, "N")? else {
            unreachable!("read_slot checked the kind")
        };
        let node = Arc::new(node);
        self.cache.insert(*pointer, Cached::Node(node.clone()));
        Ok(node)
    }

    fn load_blob(&mut self, pointer: &Pointer) -> Result<Text> {
        if let Some(Cached::Blob(value)) = self.cache.get(pointer) {
            return Ok(value);
        }
        let Stored::Blob(_, value) = self.read_checked_once(pointer, "B")? else {
            unreachable!("read_slot checked the kind")
        };
        self.cache.insert(*pointer, Cached::Blob(value.clone()));
        Ok(value)
    }

    fn allocate(&mut self, slot_bytes: u64, born_seq: u64) -> Placed {
        // Try the bytes' own size, then one size up. Slots grow a little over time as the varints in
        // their pointers get longer. Without the second try, the slots freed by the smaller ones
        // they replace would sit unused.
        let fit = slot_size_for(slot_bytes);
        for size_bytes in [fit, slot_size_for(fit + 1)] {
            if let Some(offset_bytes) = self.free.ready.get_mut(&size_bytes).and_then(Vec::pop) {
                return Placed {
                    offset_bytes,
                    size_bytes,
                    born_seq,
                };
            }
        }
        let slot = Placed {
            offset_bytes: self.end_bytes,
            size_bytes: fit,
            born_seq,
        };
        self.end_bytes += fit;
        slot
    }

    fn write_slot(&mut self, seq: u64, content: Content) -> Result<Pointer> {
        let bytes = slot_format::encode_slot(&content);
        let at = self.allocate(bytes.len() as u64, seq);
        self.pending.push((at.offset_bytes, slot_format::pad(&bytes, at.size_bytes)?));
        // A slot can be reused for an object with the same hash whose children now live elsewhere.
        // The pointer is the same, but the pointers inside differ, so drop the cached entry. The
        // new bytes in the file there have not been read back, so they have not been checked either.
        let pointer = Pointer { hash: *content.hash(), at };
        self.cache.entries.remove(&pointer);
        self.checked.remove(&pointer);
        Ok(pointer)
    }

    fn write_free_lists(&mut self, seq: u64) -> Result<Pointer> {
        // Size the slot before allocating it. Taking the free list's own slot from `ready` only
        // shortens the list, so this size is enough.
        let estimate = slot_format::encode_slot(&Content::Free([0; 16], &self.free)).len();
        let at = self.allocate(estimate as u64, seq);
        let hash = slot_format::free_list_hash(&self.free);
        let bytes = slot_format::encode_slot(&Content::Free(hash, &self.free));
        self.pending.push((at.offset_bytes, slot_format::pad(&bytes, at.size_bytes)?));
        Ok(Pointer { hash, at })
    }

    /// Writes the pending slots. Slots that sit end to end, as all appends do, are joined into one
    /// write.
    fn flush(&mut self) -> Result<()> {
        let mut writes = std::mem::take(&mut self.pending);
        writes.sort_by_key(|(offset_bytes, _)| *offset_bytes);
        let mut run: Option<(u64, Vec<u8>)> = None;
        for (offset_bytes, bytes) in writes {
            match &mut run {
                Some((start, joined)) if *start + joined.len() as u64 == offset_bytes => joined.extend(bytes),
                _ => {
                    if let Some((start, joined)) = run.take() {
                        self.file.write_all_at(&joined, start)?;
                    }
                    run = Some((offset_bytes, bytes));
                }
            }
        }
        if let Some((start, joined)) = run {
            self.file.write_all_at(&joined, start)?;
        }
        Ok(())
    }

    /// The slots of `old_root`'s tree that the new tree does not point at. These are the slots the
    /// commit replaced.
    fn replaced_slots(&mut self, old_root: Option<Pointer>, reused: &HashSet<Pointer>) -> Result<Vec<Placed>> {
        let mut slots = Vec::new();
        let mut stack: Vec<Pointer> = old_root.into_iter().collect();
        while let Some(pointer) = stack.pop() {
            if reused.contains(&pointer) {
                continue;
            }
            slots.push(pointer.at);
            let node = self.load_node(&pointer)?;
            // Nothing reaches a replaced slot, and whatever lands in it next has not been checked.
            self.checked.remove(&pointer);
            stack.extend(node.children.iter().flatten().map(|child| match child {
                Ref::Stored(child) => *child,
                Ref::New(_) => unreachable!("stored nodes point only at stored nodes"),
            }));
            for entry in &node.entries {
                if let Value::Blob(BlobRef::Stored(blob)) = entry.value
                    && !reused.contains(&blob)
                {
                    self.checked.remove(&blob);
                    slots.push(blob.at);
                }
            }
        }
        Ok(slots)
    }

    /// Moves to `ready` the slots that neither meta on disk can reach any more.
    fn release_settled(&mut self, current: u64) {
        let on_disk = [Some(current), self.previous];
        // A slot born in commit `born` and replaced in commit `replaced` is in the trees of commits
        // `born` to `replaced - 1`.
        let reachable = |born: u64, replaced: u64| on_disk.iter().flatten().any(|commit| born <= *commit && *commit < replaced);
        let mut still_replaced = Vec::new();
        for Batch { seq, slots } in std::mem::take(&mut self.free.replaced) {
            let (waiting, settled): (Vec<Placed>, Vec<Placed>) = slots.into_iter().partition(|slot| reachable(slot.born_seq, seq));
            for slot in settled {
                add_ready(&mut self.free, slot.offset_bytes, slot.size_bytes);
            }
            if !waiting.is_empty() {
                still_replaced.push(Batch { seq, slots: waiting });
            }
        }
        self.free.replaced = still_replaced;
        let mut still_retired = Vec::new();
        for batch in std::mem::take(&mut self.free.retired) {
            if on_disk.iter().flatten().any(|commit| *commit == batch.seq) {
                still_retired.push(batch); // that meta still points at this free list
                continue;
            }
            for slot in batch.slots {
                add_ready(&mut self.free, slot.offset_bytes, slot.size_bytes);
            }
        }
        self.free.retired = still_retired;
    }

    /// Runs one commit. It frees what is settled, then lets `step` write its slots and change the
    /// next meta. `step` returns the slots it replaced. Then it writes the free list, syncs, and
    /// writes the meta.
    fn transition(&mut self, step: impl FnOnce(&mut SlotStore, &mut Meta) -> Result<Vec<Placed>>) -> Result<()> {
        if let Some(failure) = &self.failure {
            return Err(Error::Unusable(format!(
                "{} is unusable after a failed write ({failure}); reopen it",
                self.file.name()
            )));
        }
        let result = self.try_transition(step);
        if let Err(error) = &result {
            self.pending.clear();
            self.failure = Some(error.to_string());
        }
        result
    }

    fn try_transition(&mut self, step: impl FnOnce(&mut SlotStore, &mut Meta) -> Result<Vec<Placed>>) -> Result<()> {
        let seq = self.current.seq + 1;
        let current = self.current.seq;
        self.release_settled(current);
        let mut next = Meta { seq, ..self.current };
        let replaced = step(self, &mut next)?;
        if !replaced.is_empty() {
            self.free.replaced.push(Batch { seq, slots: replaced });
        }
        if let Some(free) = self.current.free {
            self.free.retired.push(Batch {
                seq: self.current.seq,
                slots: vec![free.at],
            });
        }
        next.free = Some(self.write_free_lists(seq)?);
        next.end_bytes = self.end_bytes;
        self.flush()?;
        self.file.sync()?;
        let meta_offset = META_PAGES_BYTES[(seq % 2) as usize] + slot_format::HEADER.len() as u64;
        self.file.write_all_at(&slot_format::encode_meta(&next)?, meta_offset)?;
        self.previous = Some(current);
        self.current = next;
        Ok(())
    }
}

/// Reads and writes against one store. Nothing reaches the file until `commit`. The transaction
/// borrows the store mutably, which guarantees that no other commit lands while it is open.
pub struct Transaction<'s> {
    store: &'s mut SlotStore,
    root: Option<Ref>,
    /// Nodes this transaction made, by `Ref::New` index. A node becomes `None` once a later write
    /// replaces it.
    nodes: Vec<Option<Arc<Node>>>,
    blobs: HashMap<Hash, Text>,
}

/// A transaction set aside with its writes. It holds no borrow of its store. It is for a caller
/// that cannot keep a borrow between calls: JavaScript, in the wasm build. `SlotStore::resume`
/// continues it.
pub struct Suspended {
    /// The commit the transaction began on.
    base_seq: u64,
    root: Option<Ref>,
    nodes: Vec<Option<Arc<Node>>>,
    blobs: HashMap<Hash, Text>,
}

impl NodeIo for Transaction<'_> {
    fn load(&mut self, node: Ref) -> Result<Arc<Node>> {
        match node {
            Ref::New(index) => Ok(self.nodes[index].clone().expect("a replaced node is never loaded again")),
            Ref::Stored(pointer) => self.store.load_node(&pointer),
        }
    }
    fn edit(&mut self, at: Ref, node: Arc<Node>) -> Node {
        if let Ref::New(index) = at {
            self.nodes[index] = None;
        }
        Arc::unwrap_or_clone(node)
    }
    fn save(&mut self, node: Node) -> Ref {
        self.nodes.push(Some(Arc::new(node)));
        Ref::New(self.nodes.len() - 1)
    }
}

impl Transaction<'_> {
    pub fn get(&mut self, key: &str) -> Result<Option<Text>> {
        let tree = self.root;
        match mst::get(self, tree, key)? {
            None => Ok(None),
            Some(value) => self.read_value(value).map(Some),
        }
    }

    pub fn put(&mut self, key: &str, value: &str) -> Result<()> {
        if key.is_empty() {
            return Err(Error::Invalid("keys may not be empty".into()));
        }
        let hash = value_hash(value);
        let value = if value.len() > INLINE_VALUE_MAX_BYTES {
            self.blobs.insert(hash, value.into());
            Value::Blob(BlobRef::New(hash))
        } else {
            Value::Inline(value.into(), hash.into())
        };
        let tree = self.root;
        self.root = Some(mst::put(self, tree, key.into(), value)?);
        Ok(())
    }

    pub fn delete(&mut self, key: &str) -> Result<()> {
        let tree = self.root;
        self.root = mst::remove(self, tree, key)?;
        Ok(())
    }

    /// Entries with `lower <= key < upper`, in key order. A `None` bound is open.
    pub fn range(&mut self, lower: Option<&str>, upper: Option<&str>) -> Result<Vec<(Text, Text)>> {
        let mut cursor = self.cursor(lower, upper);
        let mut entries = Vec::new();
        while let Some(entry) = self.next(&mut cursor)? {
            entries.push(entry);
        }
        Ok(entries)
    }

    /// A walk over the same entries as `range`, one `next` at a time. It reads only as far as it is
    /// taken. Do not write through the transaction while a cursor is in use.
    pub fn cursor(&self, lower: Option<&str>, upper: Option<&str>) -> mst::Cursor {
        mst::Cursor::new(self.root, lower, upper)
    }

    /// The cursor's next key and value, or `None` at the end of its range.
    pub fn next(&mut self, cursor: &mut mst::Cursor) -> Result<Option<(Text, Text)>> {
        let Some(entry) = cursor.next(self)? else { return Ok(None) };
        Ok(Some((entry.key, self.read_value(entry.value)?)))
    }

    fn read_value(&mut self, value: Value) -> Result<Text> {
        match value {
            Value::Inline(text, _) => Ok(text),
            Value::Blob(BlobRef::New(hash)) => Ok(self.blobs[&hash].clone()),
            stored => self.store.stored_value(&stored),
        }
    }

    /// Sets the transaction aside with all its writes, and releases the store. Dropping the result
    /// discards the transaction.
    pub fn suspend(self) -> Suspended {
        Suspended {
            base_seq: self.store.current.seq,
            root: self.root,
            nodes: self.nodes,
            blobs: self.blobs,
        }
    }

    /// Writes nothing if the transaction changed nothing.
    pub fn commit(self) -> Result<()> {
        let Transaction { store, root, nodes, blobs } = self;
        let mut hashes = vec![None; nodes.len()];
        let new_root = root.map(|root| hash_tree(&nodes, &mut hashes, root));
        // Equal hashes mean equal trees, so there is nothing to write. This holds even if this
        // transaction built new copies of nodes.
        if new_root == store.current.root.map(|root| root.hash) {
            return Ok(());
        }
        let old_root = store.current.root;
        store.transition(|store, next| {
            let mut reused = HashSet::new();
            next.root = match root {
                None => None,
                Some(root) => Some(write_tree(store, next.seq, &nodes, &hashes, &blobs, root, &mut reused)?),
            };
            store.replaced_slots(old_root, &reused)
        })
    }
}

/// The hash of the tree at `node`. It hashes each new node once, children first.
fn hash_tree(nodes: &[Option<Arc<Node>>], hashes: &mut Vec<Option<Hash>>, node: Ref) -> Hash {
    let index = match node {
        Ref::Stored(pointer) => return pointer.hash,
        Ref::New(index) => index,
    };
    if let Some(hash) = hashes[index] {
        return hash;
    }
    let node = nodes[index].as_ref().expect("the tree reaches only live nodes");
    for child in node.children.iter().flatten() {
        hash_tree(nodes, hashes, *child);
    }
    let hash = {
        let hashes = &*hashes;
        mst::node_hash(node, &|child| hashes[child].expect("children are hashed first"))
    };
    hashes[index] = Some(hash);
    hash
}

/// Writes the new nodes and blobs bottom up, so each parent can point at where its children landed.
/// `reused` collects the old slots the new tree still points at.
fn write_tree(
    store: &mut SlotStore,
    seq: u64,
    nodes: &[Option<Arc<Node>>],
    hashes: &[Option<Hash>],
    blobs: &HashMap<Hash, Text>,
    node: Ref,
    reused: &mut HashSet<Pointer>,
) -> Result<Pointer> {
    let index = match node {
        Ref::Stored(pointer) => {
            reused.insert(pointer);
            return Ok(pointer);
        }
        Ref::New(index) => index,
    };
    let new = nodes[index].as_ref().expect("the tree reaches only live nodes");
    let mut children = Vec::with_capacity(new.children.len());
    for child in &new.children {
        children.push(match child {
            None => None,
            Some(child) => Some(Ref::Stored(write_tree(store, seq, nodes, hashes, blobs, *child, reused)?)),
        });
    }
    let mut entries = Vec::with_capacity(new.entries.len());
    for entry in &new.entries {
        let value = match &entry.value {
            Value::Blob(BlobRef::Stored(pointer)) => {
                reused.insert(*pointer);
                entry.value.clone()
            }
            // A blob gets a slot per entry, even when two entries share a value, so that each blob
            // slot has exactly one parent and is freed exactly when that parent is.
            Value::Blob(BlobRef::New(hash)) => Value::Blob(BlobRef::Stored(store.write_slot(seq, Content::Blob(*hash, &blobs[hash]))?)),
            Value::Inline(..) => entry.value.clone(),
        };
        entries.push(mst::Entry {
            key: entry.key.clone(),
            value,
        });
    }
    let hash = hashes[index].expect("the tree was hashed before it is written");
    let stored = Node {
        level: new.level,
        entries,
        children,
    };
    let pointer = store.write_slot(seq, Content::Node(hash, &stored))?;
    // The next transaction starts by reading this path. Without this, it would read each node back
    // from the file and hash it again.
    store.cache.insert(pointer, Cached::Node(Arc::new(stored)));
    Ok(pointer)
}
