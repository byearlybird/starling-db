// The byte layout of the slot store's file (slots.rs). Hashes are 16 raw bytes. Numbers are varints:
// 7 bits per byte, low bits first.
//
//   "starlingdb 1\n"
//   meta, 128 bytes, twice:  <body length u8> <body> <xxh3-128(body), little-endian>, zero padded
//     body:                  seq, root, free list, end
//   slot:                    <checksum: 8 bytes> <kind: N, B or F as ASCII> <hash: 16 bytes> <payload length> <payload>, zero padded
//     checksum:              xxh3-64 of the bytes from the kind to the payload's end, little-endian
//     node payload:          level, entry count, child, then per entry: key, value, child
//     value:                 0 <text>  inline   |  1 <pointer>  blob
//     blob payload:          the value's UTF-8 bytes
//     free list payload:     ready groups, each <size> <count> <offset>…;
//                            replaced batches, each <commit> <count> (<size> <offset> <born>)…;
//                            retired batches, the same
//   pointer:                 0 (none)  |  1 <hash: 16 bytes> <offset> <size> <born>
//   text:                    <byte length> <UTF-8 bytes>
use std::ops::Range;
use std::sync::Arc;
use std::sync::OnceLock;

use crate::hash::{Hash, checksum};
use crate::mst::{BlobRef, Entry, Node, Placed, Pointer, Probe, Ref, Value, stored_node_hash, value_hash};
use crate::slots::{Batch, Check, Content, FreeLists, Meta, Stored, add_ready};
use crate::text::Text;
use crate::{Error, Result};
use xxhash_rust::xxh3::xxh3_64;

pub const HEADER: &[u8] = b"starlingdb 1\n";
const CHECKSUM_BYTES: usize = 8;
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

/// Every read is bounds-checked. A read returns `None` if the input is short or malformed.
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
    /// Reads at most 8 bytes, which hold 56 bits. That is more than any offset or commit number needs.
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
    /// Returns where a text's bytes are, so `Text::slice` can share them rather than copy them.
    fn text_range(&mut self) -> Option<Range<usize>> {
        let length = self.varint()? as usize;
        self.raw(length)?;
        Some(self.at - length..self.at)
    }
    fn hash(&mut self) -> Option<Hash> {
        self.raw(16)?.try_into().ok()
    }
    fn value(&mut self) -> Option<RawValue> {
        match self.byte()? {
            0 => Some(RawValue::Inline(self.text_range()?)),
            1 => Some(RawValue::Blob(self.pointer()??)),
            _ => None,
        }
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

/// A node entry's value, read but not yet checked as UTF-8: where its inline text is, or its blob.
enum RawValue {
    Inline(Range<usize>),
    Blob(Pointer),
}

impl RawValue {
    fn decode(self, slot: &Arc<[u8]>) -> Option<Value> {
        Some(match self {
            RawValue::Inline(range) => Value::Inline(Text::slice(slot, range)?, OnceLock::new()),
            RawValue::Blob(blob) => Value::Blob(BlobRef::Stored(blob)),
        })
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

/// Reads a node from `input`, whose bytes are the start of `slot`. The node's keys and values
/// share `slot`.
fn read_node(input: &mut Reader, slot: &Arc<[u8]>) -> Option<Node> {
    let level = u32::from(input.byte()?);
    let count = input.varint()?;
    let mut children = vec![input.pointer()?.map(Ref::Stored)];
    let mut entries: Vec<Entry> = Vec::new();
    for _ in 0..count {
        let key = Text::slice(slot, input.text_range()?)?;
        if entries.last().is_some_and(|previous| *previous.key >= *key) {
            return None;
        }
        let value = input.value()?.decode(slot)?;
        entries.push(Entry { key, value });
        children.push(input.pointer()?.map(Ref::Stored));
    }
    // No node is stored empty, because a tree with no keys has no root at all.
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
    Some(free)
}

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
    slot[1 + body.len()..1 + body.len() + 16].copy_from_slice(&checksum(&body));
    Ok(slot)
}

pub fn decode_meta(bytes: &[u8]) -> Option<Meta> {
    let length = usize::from(*bytes.first()?);
    if length == 0 || 1 + length + 16 > bytes.len() {
        return None;
    }
    let body = &bytes[1..1 + length];
    if checksum(body) != bytes[1 + length..1 + length + 16] {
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

/// Encodes `content` without padding. `pad` stretches it to fill a slot.
pub fn encode_slot(content: &Content) -> Vec<u8> {
    match content {
        Content::Node(hash, node) => {
            let mut payload = Vec::with_capacity(512);
            write_node(&mut payload, node);
            slot_bytes(b'N', hash, &payload)
        }
        Content::Blob(hash, value) => slot_bytes(b'B', hash, value.as_bytes()),
    }
}

/// Encodes a free list's slot without padding, and returns the checksum that names it.
pub fn encode_free_slot(free: &FreeLists) -> (Hash, Vec<u8>) {
    let payload = free_list_bytes(free);
    let hash = checksum(&payload);
    (hash, slot_bytes(b'F', &hash, &payload))
}

fn slot_bytes(kind: u8, hash: &Hash, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 32);
    out.extend_from_slice(&[0; CHECKSUM_BYTES]);
    out.push(kind);
    out.extend_from_slice(hash);
    varint(&mut out, payload.len() as u64);
    out.extend_from_slice(payload);
    let checksum = xxh3_64(&out[CHECKSUM_BYTES..]);
    out[..CHECKSUM_BYTES].copy_from_slice(&checksum.to_le_bytes());
    out
}

/// Looks for `key` in a node's slot, reading the slot's bytes only up to where `key` belongs, and
/// decoding nothing else. Only the value it returns is checked as UTF-8. The slot's checksum must
/// have been checked when it was read. `None` for a slot that is not a well-formed node.
pub fn probe_node(slot: &Arc<[u8]>, key: &str) -> Option<Probe> {
    let (_, kind, _, payload) = header(slot)?;
    if kind != b'N' {
        return None;
    }
    let mut input = Reader {
        bytes: &slot[..payload.end],
        at: payload.start,
    };
    input.byte()?; // the level
    let count = input.varint()?;
    if count == 0 {
        return None;
    }
    let mut below = input.pointer()?;
    for _ in 0..count {
        let order = slot[input.text_range()?].cmp(key.as_bytes());
        if order == std::cmp::Ordering::Greater {
            break; // `key` sorts before this entry, so it is under the child before it
        }
        let value = input.value()?;
        if order == std::cmp::Ordering::Equal {
            return Some(Probe::Found(value.decode(slot)?));
        }
        below = input.pointer()?;
    }
    Some(Probe::Below(below.map(Ref::Stored)))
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

/// A slot's checksum, kind and hash, and where its payload is. It does not check the checksum.
fn header(slot: &[u8]) -> Option<(u64, u8, Hash, Range<usize>)> {
    let mut input = Reader { bytes: slot, at: 0 };
    let checksum = u64::from_le_bytes(input.raw(CHECKSUM_BYTES)?.try_into().ok()?);
    let kind = input.byte()?;
    let hash = input.hash()?;
    let length = input.varint()? as usize;
    let start = input.at;
    input.raw(length)?;
    Some((checksum, kind, hash, start..start + length))
}

/// Returns the kind and hash that `slot` names, or `None` unless its checksum matches its bytes.
pub fn check_slot(slot: &[u8]) -> Option<(u8, Hash)> {
    let (checksum, kind, hash, payload) = header(slot)?;
    (xxh3_64(&slot[CHECKSUM_BYTES..payload.end]) == checksum).then_some((kind, hash))
}

/// Decodes what `slot` holds. A node's keys and values, and a blob's value, share `slot` rather
/// than copy out of it. It does not check the slot's checksum, which `check_slot` checked when the
/// slot was read. Under `Check::Contents`, it returns `None` unless the contents hash to the hash
/// that the slot names.
pub fn decode_slot(slot: &Arc<[u8]>, check: Check) -> Option<Stored> {
    let hashed = check == Check::Contents;
    let (_, kind, hash, payload) = header(slot)?;
    match kind {
        b'N' => {
            // Keep reading from the payload's start in the slot itself, so positions are positions in `slot`.
            let mut body = Reader {
                bytes: &slot[..payload.end],
                at: payload.start,
            };
            let node = read_node(&mut body, slot)?;
            (body.at == body.bytes.len() && (!hashed || stored_node_hash(&node) == hash)).then_some(Stored::Node(hash, node))
        }
        b'B' => {
            let value = Text::slice(slot, payload)?;
            (!hashed || value_hash(&value) == hash).then_some(Stored::Blob(hash, value))
        }
        b'F' => {
            let bytes = &slot[payload];
            let free = read_free_lists(&mut Reader { bytes, at: 0 })?;
            (!hashed || checksum(bytes) == hash).then_some(Stored::Free(hash, free))
        }
        _ => None,
    }
}
