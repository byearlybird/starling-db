// What a record is, its one encoding, and the rule that merges two copies of it. Pure.
//
// A live record's encoding is its stamp on the first line, then one line per field in name order:
//
//   7.phone
//   done false
//   title "Buy milk"
//
// The stamp is `<counter>.<device>`: the write the whole record holds. A field line is
// `<name> <JSON>`. A deleted record is the single line `deleted`.
//
// A merge keeps one of the two records whole and never builds a third. So everything below the
// local writes and reads handles a record as its text, unread but for the stamp.
use serde_json::Value as Json;

use crate::{Error, Result};

/// A record's fields as an app reads and writes them.
pub type Values = serde_json::Map<String, Json>;

/// When a record was written: later counters win, and the device settles ties.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    pub counter: u64,
    pub device: String,
}

/// A record read out of its text, for code that builds or inspects one. The store keeps the text.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Live(Stamp, Values),
    /// Deleting retires the ID for good, so a deletion keeps winning however late it arrives.
    Deleted,
}

const KEY_SEPARATOR: char = '/';

/// The tree key of a record: `<collection>/<id>`, so a collection is one key range.
pub fn record_key(collection: &str, id: &str) -> Result<String> {
    check_name(collection, "collection")?;
    check_name(id, "record id")?;
    Ok(format!("{collection}{KEY_SEPARATOR}{id}"))
}

pub fn parse_record_key(key: &str) -> Option<(&str, &str)> {
    let (collection, id) = key.split_once(KEY_SEPARATOR)?;
    let valid = !collection.is_empty() && !id.is_empty() && !id.contains(KEY_SEPARATOR);
    valid.then_some((collection, id))
}

fn check_name(name: &str, what: &str) -> Result<()> {
    if name.is_empty() || name.contains(KEY_SEPARATOR) {
        return Err(Error::Invalid(format!(
            "{what} {name:?} must be non-empty and must not contain \"{KEY_SEPARATOR}\""
        )));
    }
    Ok(())
}

/// Whitespace separates the parts of a field line, so neither a field name nor a device may hold any.
pub fn check_token(token: &str, what: &str) -> Result<()> {
    if token.is_empty() || token.contains(char::is_whitespace) {
        return Err(Error::Invalid(format!("{what} {token:?} must be non-empty with no whitespace")));
    }
    Ok(())
}

fn damaged(text: &str, problem: &str) -> Error {
    Error::Damaged(format!("not a record ({problem}): {:?}", text.chars().take(60).collect::<String>()))
}

pub const DELETED: &str = "deleted";

pub fn is_deleted(text: &str) -> bool {
    text == DELETED
}

/// A record's first line: its stamp, or `deleted`. It is all of a record a merge needs to read,
/// unless two stamps are equal.
pub fn head(text: &str) -> &str {
    text.split('\n').next().unwrap_or(text)
}

/// The counter and device of a live record's head.
fn stamp_parts(head: &str) -> Option<(u64, &str)> {
    let (counter, device) = head.split_once('.')?;
    Some((counter.parse().ok()?, device))
}

/// The stamp a live record was written at.
pub fn stamp_of(text: &str) -> Result<Stamp> {
    let (counter, device) = stamp_parts(head(text)).ok_or_else(|| damaged(text, "bad stamp"))?;
    Ok(Stamp {
        counter,
        device: device.into(),
    })
}

/// How two records' heads stand in a merge: the greater wins. A deletion is above every write.
/// `None` if either is not a head, or both are the same stamp: then the whole texts decide.
pub fn compare_heads(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering::*;
    match (is_deleted(a), is_deleted(b)) {
        (true, true) => Some(Equal),
        (true, false) => Some(Greater),
        (false, true) => Some(Less),
        (false, false) => Some(stamp_parts(a)?.cmp(&stamp_parts(b)?)).filter(|order| *order != Equal),
    }
}

/// The merge rule: whether `theirs` replaces `ours`. A deletion wins over every write, otherwise
/// the higher stamp does, and equal stamps go to the greater text so neither side's view decides.
/// The winner is kept whole, so merging is commutative, associative and idempotent: copies merge in
/// any order, any number of times, and every store ends with the same record.
pub fn wins(theirs: &str, ours: &str) -> bool {
    match compare_heads(head(theirs), head(ours)) {
        Some(order) => order.is_gt(),
        None => theirs > ours,
    }
}

pub fn encode(record: &Record) -> String {
    let Record::Live(stamp, values) = record else {
        return DELETED.into();
    };
    let mut text = Vec::with_capacity(256);
    text.extend_from_slice(format!("{}.{}", stamp.counter, stamp.device).as_bytes());
    for (name, value) in values {
        text.push(b'\n');
        text.extend_from_slice(name.as_bytes());
        text.push(b' ');
        // One text per value: serde_json keeps object keys sorted and prints each number one way.
        serde_json::to_writer(&mut text, value).expect("JSON values serialize");
    }
    String::from_utf8(text).expect("serde_json writes UTF-8")
}

/// The field lines of a live record's text, each as (name, JSON).
fn field_lines(text: &str) -> impl Iterator<Item = Result<(&str, &str)>> {
    text.split('\n')
        .skip(1)
        .map(move |line| line.split_once(' ').ok_or_else(|| damaged(text, "bad field line")))
}

/// The values of a live record this store holds, leaving the stamp unread. Everything a store
/// holds was written by `encode` or passed `decode`, and the slot it sits in is checked against
/// its hash, so the text is not checked for its spelling again.
pub fn stored_values(text: &str) -> Result<Values> {
    let mut values = Values::new();
    for line in field_lines(text) {
        let (name, json) = line?;
        values.insert(name.to_owned(), serde_json::from_str(json).map_err(|_| damaged(text, "bad JSON"))?);
    }
    Ok(values)
}

/// The JSON text of one field of a record this store holds, leaving the other fields unread.
/// `None` if the record is deleted or has no such field.
pub fn stored_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split('\n').skip(1).find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
}

/// Reads a record from another store, refusing any text that is not exactly what `encode`
/// produces, or that holds a field name or device this store would not write. A merge keeps the
/// text as it came, so it must be one every read here understands.
pub fn decode(text: &str) -> Result<Record> {
    if is_deleted(text) {
        return Ok(Record::Deleted);
    }
    let (stamp, values) = (stamp_of(text)?, stored_values(text)?);
    check_token(&stamp.device, "device")?;
    for name in values.keys() {
        check_token(name, "field name")?;
    }
    let record = Record::Live(stamp, values);
    if encode(&record) != text {
        return Err(damaged(text, "not in canonical form"));
    }
    Ok(record)
}
