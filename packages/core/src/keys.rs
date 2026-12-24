// How a record's names become a key of the file's tree. Keys sort as bytes, and the tree keeps them
// in that order:
//
//   <collection> 0 <id> 0            a record
//   <collection> 0 <id> 0 <number>   the rest of a record too long for one entry: 1, 2, 3...
//
// So a collection's records are side by side in the order of their IDs, and the entries of one
// record are too. A zero byte inside a name is written as 0 255. No UTF-8 holds the byte 255, so
// that is never read as the end of the name.
//
// A sync cuts the keys into ranges. It writes a cut as text, `<collection>/<start of an ID>`, or as
// the start of a collection's name. Any text is a cut, and none falls inside a record.
use crate::{Error, Result};

/// After every key.
pub const END: &[u8] = &[255];

/// The most bytes a collection's name or an ID may take, so that a tree page holds several keys.
const NAME_MAX_BYTES: usize = 200;

fn write(name: &str, key: &mut Vec<u8>) {
    for byte in name.bytes() {
        key.push(byte);
        if byte == 0 {
            key.push(255);
        }
    }
}

/// Splits off the name that `key` starts with. Gives what `write` wrote, and what comes after the
/// name's end. That is `None` if the name has no end.
fn split_name(key: &[u8]) -> (Vec<u8>, Option<&[u8]>) {
    let mut name = Vec::with_capacity(key.len());
    let mut at = 0;
    while at < key.len() {
        if key[at] == 0 && key.get(at + 1) != Some(&255) {
            return (name, Some(&key[at + 1..]));
        }
        name.push(key[at]);
        at += if key[at] == 0 { 2 } else { 1 };
    }
    (name, None)
}

/// Adds a name and its end to `key`. Fails for a name that no collection or record can have.
fn push_name(name: &str, what: &str, key: &mut Vec<u8>) -> Result<()> {
    if name.is_empty() || name.contains('/') {
        return Err(Error::Invalid(format!(
            "{what} {name:?} must be non-empty and must not contain \"/\""
        )));
    }
    if name.len() > NAME_MAX_BYTES {
        return Err(Error::Invalid(format!(
            "{:?}... is too long: a collection's name and an ID may each take {NAME_MAX_BYTES} bytes",
            name.chars().take(60).collect::<String>()
        )));
    }
    write(name, key);
    key.push(0);
    Ok(())
}

/// What the keys of a collection's records start with. `after` gives the end of them.
pub fn of_collection(collection: &str) -> Result<Vec<u8>> {
    let mut key = Vec::new();
    push_name(collection, "collection", &mut key)?;
    Ok(key)
}

pub fn of_record(collection: &str, id: &str) -> Result<Vec<u8>> {
    let mut key = of_collection(collection)?;
    push_name(id, "record id", &mut key)?;
    Ok(key)
}

/// The end of the keys that start with `start`: a collection's, or one record's.
pub fn after(start: &[u8]) -> Vec<u8> {
    [start, END].concat()
}

/// The collection and ID that `of_record` made a key of.
pub fn names(key: &[u8]) -> Result<(String, String)> {
    let (collection, rest) = split_name(key);
    let (id, _) = split_name(rest.unwrap_or_default());
    match (String::from_utf8(collection), String::from_utf8(id)) {
        (Ok(collection), Ok(id)) => Ok((collection, id)),
        _ => Err(Error::Damaged(format!("{key:?} is not a record key"))),
    }
}

/// The last cut that is not after `key`, as text.
pub fn cut_text(key: &[u8]) -> String {
    let (mut text, rest) = split_name(key);
    if let Some(rest) = rest {
        text.push(b'/');
        text.extend(split_name(rest).0);
    }
    // The tree shortens the keys it compares with, which may split a character.
    let whole = std::str::from_utf8(&text).map_or_else(|error| error.valid_up_to(), str::len);
    text.truncate(whole);
    String::from_utf8(text).expect("cut to its valid part")
}

/// Where a cut is among the keys.
pub fn cut(text: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(text.len() + 1);
    match text.split_once('/') {
        Some((collection, id)) => {
            write(collection, &mut key);
            key.push(0);
            write(id, &mut key);
        }
        None => write(text, &mut key),
    }
    key
}
