// How the slot store's file (slots.rs) is spelled in bytes. Hashes are 16 raw bytes and numbers are
// varints (7 bits a byte, low first).
//
//   "starlingdb 1\n"
//   meta, 128 bytes, twice:  <body length u8> <body> <first 16 bytes of sha256(body)>, zero padded
//     body:                  seq, root, free list, end
//   slot:                    <kind: N, B or F as ASCII> <hash: 16 bytes> <payload length> <payload>, zero padded
//     node payload:          level, entry count, child, then per entry: key, value, child
//     value:                 0 <text>  inline   |  1 <pointer>  blob
//     blob payload:          the value's UTF-8 bytes
//     free list payload:     ready groups, each <size> <count> <offset>…;
//                            replaced batches, each <commit> <count> (<size> <offset> <born>)…;
//                            retired batches, the same;
//                            kept roots, each <name> <commit> <pointer>
//   pointer:                 0 (none)  |  1 <hash: 16 bytes> <offset> <size> <born>
//   text:                    <byte length> <UTF-8 bytes>
use std::cell::OnceCell;
use std::ops::Range;
use std::rc::Rc;

use crate::hash::{Hash, hash_of};
use crate::mst::{BlobRef, Entry, Node, Placed, Pointer, Ref, Value, stored_node_hash, value_hash};
use crate::slots::{Batch, Check, Content, FreeLists, Kept, Meta, Stored, add_ready};
use crate::text::Text;
use crate::{Error, Result};

pub const HEADER: &[u8] = b"starlingdb 1\n";
pub const META_BYTES: usize = 128;

fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 128 {
        out.push((value & 127) as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

fn text(out: &mut Vec<u8>, value: &str) {
    varint(out, value.len() as u64);
    out.extend_from_slice(value.as_bytes());
}

fn pointer(out: &mut Vec<u8>, pointer: Option<&Pointer>) {
    let Some(pointer) = pointer else { return out.push(0) };
    out.push(1);
    out.extend_from_slice(&pointer.hash);
    varint(out, pointer.at.offset_bytes);
    varint(out, pointer.at.size_bytes);
    varint(out, pointer.at.born_seq);
}

/// Every read is bounds-checked and gives `None` on a short or malformed input.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(byte)
    }
    fn raw(&mut self, count: usize) -> Option<&'a [u8]> {
        let bytes = self.bytes.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(bytes)
    }
    /// At most 8 bytes: 56 bits, more than any offset or commit number needs.
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..=49).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return Some(value);
            }
        }
        None
    }
    fn text(&mut self) -> Option<&'a str> {
        let length = self.varint()? as usize;
        std::str::from_utf8(self.raw(length)?).ok()
    }
    /// Where a text's bytes are, for `Text::slice` to share rather than copy.
    fn text_range(&mut self) -> Option<Range<usize>> {
        let length = self.varint()? as usize;
        self.raw(length)?;
        Some(self.at - length..self.at)
    }
    fn hash(&mut self) -> Option<Hash> {
        self.raw(16)?.try_into().ok()
    }
    fn pointer(&mut self) -> Option<Option<Pointer>> {
        match self.byte()? {
            0 => Some(None),
            1 => {
                let hash = self.hash()?;
                let at = Placed {
                    offset_bytes: self.varint()?,
                    size_bytes: self.varint()?,
                    born_seq: self.varint()?,
                };
                Some(Some(Pointer { hash, at }))
            }
            _ => None,
        }
    }
}

fn stored(child: &Option<Ref>) -> Option<&Pointer> {
    match child {
        None => None,
        Some(Ref::Stored(pointer)) => Some(pointer),
        Some(Ref::New(index)) => panic!("cannot store new node {index} before its children"),
    }
}

fn write_node(out: &mut Vec<u8>, node: &Node) {
    out.push(node.level as u8);
    varint(out, node.entries.len() as u64);
    pointer(out, stored(&node.children[0]));
    for (entry, child) in node.entries.iter().zip(&node.children[1..]) {
        text(out, &entry.key);
        match &entry.value {
            Value::Inline(value, _) => {
                out.push(0);
                text(out, value);
            }
            Value::Blob(BlobRef::Stored(blob)) => {
                out.push(1);
                pointer(out, Some(blob));
            }
            Value::Blob(BlobRef::New(_)) => panic!("cannot store a node before its blobs"),
        }
        pointer(out, stored(child));
    }
}

/// The node in `input`, which reads the first bytes of `slot`. Its keys and values share `slot`.
fn read_node(input: &mut Reader, slot: &Rc<[u8]>) -> Option<Node> {
    let level = u32::from(input.byte()?);
    let count = input.varint()?;
    let mut children = vec![input.pointer()?.map(Ref::Stored)];
    let mut entries: Vec<Entry> = Vec::new();
    for _ in 0..count {
        let key = Text::slice(slot, input.text_range()?)?;
        if entries.last().is_some_and(|previous| *previous.key >= *key) {
            return None;
        }
        let value = match input.byte()? {
            0 => Value::Inline(Text::slice(slot, input.text_range()?)?, OnceCell::new()),
            1 => Value::Blob(BlobRef::Stored(input.pointer()??)),
            _ => return None,
        };
        entries.push(Entry { key, value });
        children.push(input.pointer()?.map(Ref::Stored));
    }
    if count == 0 {
        return None;
    }
    Some(Node { level, entries, children })
}

fn free_list_bytes(free: &FreeLists) -> Vec<u8> {
    let mut out = Vec::new();
    let ready: Vec<_> = free.ready.iter().filter(|(_, offsets)| !offsets.is_empty()).collect();
    varint(&mut out, ready.len() as u64);
    for (size, offsets) in ready {
        varint(&mut out, *size);
        varint(&mut out, offsets.len() as u64);
        for offset in offsets {
            varint(&mut out, *offset);
        }
    }
    for batches in [&free.replaced, &free.retired] {
        varint(&mut out, batches.len() as u64);
        for Batch { seq, slots } in batches {
            varint(&mut out, *seq);
            varint(&mut out, slots.len() as u64);
            for slot in slots {
                varint(&mut out, slot.size_bytes);
                varint(&mut out, slot.offset_bytes);
                varint(&mut out, slot.born_seq);
            }
        }
    }
    varint(&mut out, free.kept.len() as u64);
    for Kept { name, seq, root } in &free.kept {
        text(&mut out, name);
        varint(&mut out, *seq);
        pointer(&mut out, Some(root));
    }
    out
}

fn read_free_lists(input: &mut Reader) -> Option<FreeLists> {
    let mut free = FreeLists::default();
    for _ in 0..input.varint()? {
        let size_bytes = input.varint()?;
        for _ in 0..input.varint()? {
            add_ready(&mut free, input.varint()?, size_bytes);
        }
    }
    for replaced in [true, false] {
        for _ in 0..input.varint()? {
            let seq = input.varint()?;
            let mut slots = Vec::new();
            for _ in 0..input.varint()? {
                slots.push(Placed {
                    size_bytes: input.varint()?,
                    offset_bytes: input.varint()?,
                    born_seq: input.varint()?,
                });
            }
            let batches = if replaced { &mut free.replaced } else { &mut free.retired };
            batches.push(Batch { seq, slots });
        }
    }
    for _ in 0..input.varint()? {
        free.kept.push(Kept {
            name: input.text()?.into(),
            seq: input.varint()?,
            root: input.pointer()??,
        });
    }
    Some(free)
}

/// `<body length u8> <body> <first 16 bytes of sha256(body)>`, zero padded.
pub fn encode_meta(meta: &Meta) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    varint(&mut body, meta.seq);
    pointer(&mut body, meta.root.as_ref());
    pointer(&mut body, meta.free.as_ref());
    varint(&mut body, meta.end_bytes);
    if 1 + body.len() + 16 > META_BYTES {
        return Err(Error::Invalid(format!(
            "meta is {} bytes; a meta slot holds {}",
            body.len(),
            META_BYTES - 17
        )));
    }
    let mut slot = vec![0; META_BYTES];
    slot[0] = body.len() as u8;
    slot[1..1 + body.len()].copy_from_slice(&body);
    slot[1 + body.len()..1 + body.len() + 16].copy_from_slice(&hash_of(&[&body]));
    Ok(slot)
}

pub fn decode_meta(bytes: &[u8]) -> Option<Meta> {
    let length = usize::from(*bytes.first()?);
    if length == 0 || 1 + length + 16 > bytes.len() {
        return None;
    }
    let body = &bytes[1..1 + length];
    if hash_of(&[body]) != bytes[1 + length..1 + length + 16] {
        return None;
    }
    let mut input = Reader { bytes: body, at: 0 };
    let meta = Meta {
        seq: input.varint()?,
        root: input.pointer()?,
        free: input.pointer()?,
        end_bytes: input.varint()?,
    };
    (input.at == body.len()).then_some(meta)
}

pub fn free_list_hash(free: &FreeLists) -> Hash {
    hash_of(&[b"F ", &free_list_bytes(free)])
}

/// `<kind> <hash: 16 bytes> <payload length> <payload>`, the fewest bytes; `pad` stretches it to a slot.
pub fn encode_slot(content: &Content) -> Vec<u8> {
    let payload = match content {
        Content::Node(_, node) => {
            let mut out = Vec::with_capacity(512);
            write_node(&mut out, node);
            out
        }
        Content::Blob(_, value) => value.as_bytes().to_vec(),
        Content::Free(_, free) => free_list_bytes(free),
    };
    let mut out = Vec::with_capacity(payload.len() + 24);
    out.push(content.kind());
    out.extend_from_slice(content.hash());
    varint(&mut out, payload.len() as u64);
    out.extend_from_slice(&payload);
    out
}

pub fn pad(bytes: &[u8], size_bytes: u64) -> Result<Vec<u8>> {
    if bytes.len() as u64 > size_bytes {
        return Err(Error::Invalid(format!(
            "a {size_bytes}-byte slot cannot hold {} bytes",
            bytes.len()
        )));
    }
    let mut padded = vec![0; size_bytes as usize];
    padded[..bytes.len()].copy_from_slice(bytes);
    Ok(padded)
}

/// What `slot` holds. A node's keys and values, and a blob's value, share `slot` rather than copy
/// out of it. Under `Check::Contents`, `None` unless the contents hash to the hash the slot names;
/// `Check::Name` leaves that hashing out, and gives back whatever well-formed contents are there.
pub fn decode_slot(slot: &Rc<[u8]>, check: Check) -> Option<Stored> {
    let hashed = check == Check::Contents;
    let mut input = Reader { bytes: slot, at: 0 };
    let kind = input.byte()?;
    let hash = input.hash()?;
    let length = input.varint()? as usize;
    let start = input.at;
    let payload = input.raw(length)?;
    match kind {
        b'N' => {
            // Read on from `start` in the slot itself, so positions are positions in `slot`.
            let mut body = Reader {
                bytes: &slot[..start + length],
                at: start,
            };
            let node = read_node(&mut body, slot)?;
            (body.at == body.bytes.len() && (!hashed || stored_node_hash(&node) == hash)).then_some(Stored::Node(hash, node))
        }
        b'B' => {
            let value = Text::slice(slot, start..start + length)?;
            (!hashed || value_hash(&value) == hash).then_some(Stored::Blob(hash, value))
        }
        b'F' if !hashed || hash_of(&[b"F ", payload]) == hash => {
            Some(Stored::Free(hash, read_free_lists(&mut Reader { bytes: payload, at: 0 })?))
        }
        _ => None,
    }
}
