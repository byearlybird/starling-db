// What a record is, its one encoding, and the rule that merges two copies of it. Pure.
//
// A record's encoding is its state on the first line, then one line per field in name order:
//
//   live
//   done 7.phone false
//   title 3.laptop "Buy milk"
//
// A field line is `<name> <counter>.<device> <JSON>`; the middle part is the stamp the field was
// written at. A deleted record is the single line `deleted`. Each record has exactly one encoding,
// so two stores holding the same records hold the same bytes and have the same root hash.
use std::collections::BTreeMap;

use serde_json::Value as Json;

use crate::{Error, Result};

/// A record's fields as an app reads and writes them.
pub type Values = serde_json::Map<String, Json>;

/// When a field was written: later counters win, and the device settles ties.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    pub counter: u64,
    pub device: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub stamp: Stamp,
    pub value: Json,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Live(BTreeMap<String, Field>),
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

/// One text per value: serde_json keeps object keys sorted and prints each number one way.
fn json_text(value: &Json) -> String {
    value.to_string()
}

/// Commutative, associative and idempotent, so copies merge in any order, any number of times, and
/// every store ends with the same record. A deletion wins over every write. Otherwise each field
/// comes from the higher stamp, and equal stamps go to the greater value so neither side's view decides.
pub fn merge(a: Record, b: Record) -> Record {
    let (Record::Live(mut fields), Record::Live(theirs)) = (a, b) else {
        return Record::Deleted;
    };
    for (name, field) in theirs {
        let wins = match fields.get(&name) {
            None => true,
            Some(current) => (&field.stamp, json_text(&field.value)) > (&current.stamp, json_text(&current.value)),
        };
        if wins {
            fields.insert(name, field);
        }
    }
    Record::Live(fields)
}

/// Refuses a record from another store that holds a field name or device this store would not
/// write: its encoding would read back as some other record, or not at all.
pub fn check(record: &Record) -> Result<()> {
    let Record::Live(fields) = record else { return Ok(()) };
    for (name, field) in fields {
        check_token(name, "field name")?;
        check_token(&field.stamp.device, "device")?;
    }
    Ok(())
}

/// The highest counter among a record's stamps: a write stamped above it wins over all of them.
pub fn max_counter(fields: &BTreeMap<String, Field>) -> u64 {
    fields.values().map(|field| field.stamp.counter).max().unwrap_or(0)
}

pub fn encode(record: &Record) -> String {
    let Record::Live(fields) = record else { return "deleted".into() };
    let mut text = String::from("live");
    for (name, Field { stamp, value }) in fields {
        text.push_str(&format!("\n{name} {}.{} {}", stamp.counter, stamp.device, json_text(value)));
    }
    text
}

fn damaged(text: &str, problem: &str) -> Error {
    Error::Damaged(format!("not a record ({problem}): {:?}", text.chars().take(60).collect::<String>()))
}

/// The field lines of a live record's text, each as (name, stamp, JSON).
fn field_lines(text: &str) -> Result<impl Iterator<Item = Result<(&str, &str, &str)>>> {
    let mut lines = text.split('\n');
    if lines.next() != Some("live") {
        return Err(damaged(text, "unknown state"));
    }
    Ok(lines.map(move |line| {
        let mut parts = line.splitn(3, ' ');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(name), Some(stamp), Some(json)) => Ok((name, stamp, json)),
            _ => Err(damaged(text, "bad field line")),
        }
    }))
}

pub fn is_deleted(text: &str) -> bool {
    text == "deleted"
}

/// Reads a record this store wrote. Everything a store writes comes from `encode`, and the slot it
/// sits in is checked against its hash, so the text is not checked for its spelling again.
pub fn parse(text: &str) -> Result<Record> {
    if is_deleted(text) {
        return Ok(Record::Deleted);
    }
    let mut fields = BTreeMap::new();
    for line in field_lines(text)? {
        let (name, stamp, json) = line?;
        let (counter, device) = stamp.split_once('.').ok_or_else(|| damaged(text, "bad stamp"))?;
        let stamp = Stamp {
            counter: counter.parse().map_err(|_| damaged(text, "bad stamp"))?,
            device: device.into(),
        };
        let value = serde_json::from_str(json).map_err(|_| damaged(text, "bad JSON"))?;
        fields.insert(name.to_owned(), Field { stamp, value });
    }
    Ok(Record::Live(fields))
}

/// Reads a record from another store, refusing any text that is not exactly what `encode` produces:
/// a second spelling of a record would give two stores with the same records different root hashes.
pub fn decode(text: &str) -> Result<Record> {
    let record = parse(text)?;
    if encode(&record) != text {
        return Err(damaged(text, "not in canonical form"));
    }
    check(&record)?;
    Ok(record)
}

/// The values of a live record this store wrote, leaving the stamps unread.
pub fn stored_values(text: &str) -> Result<Values> {
    let mut values = Values::new();
    for line in field_lines(text)? {
        let (name, _, json) = line?;
        values.insert(name.to_owned(), serde_json::from_str(json).map_err(|_| damaged(text, "bad JSON"))?);
    }
    Ok(values)
}

/// The JSON text of one field of a record this store wrote, leaving the other fields unread.
/// `None` if the record is deleted or has no such field.
pub fn stored_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split('\n').skip(1).find_map(|line| {
        let after_name = line.strip_prefix(name)?.strip_prefix(' ')?;
        Some(after_name.split_once(' ')?.1)
    })
}
