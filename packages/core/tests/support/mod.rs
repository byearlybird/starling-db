// What the tests ask of a database that no app does: every record as it is stored, and what became
// of an ID. rust.rs holds the calls that a Rust program would make.
use std::collections::BTreeMap;

use serde_json::Value as Json;
use starling_db::records::{self, DELETED, LIVE};
use starling_db::{Change, Db, Error, Range, Result, Stamp, SyncRequest, Tx, Values};

pub mod rust;
#[allow(unused_imports)]
pub use rust::{RustDb, RustTx};

#[allow(dead_code)]
pub const MIN_SYNC_BUDGET_BYTES: usize = 32 * 1024;

pub trait Whole {
    /// Lists every record in order of collection and ID, in the form another copy merges.
    fn changes(&mut self) -> Result<Vec<Change>>;
}

impl Whole for Db {
    fn changes(&mut self) -> Result<Vec<Change>> {
        // What a copy with no records is sent, all in one answer.
        let everything = Range {
            from: String::new(),
            to: None,
            root: None,
        };
        let request = SyncRequest {
            ranges: vec![everything],
            ..SyncRequest::default()
        };
        Ok(self.answer_sync_within(&request, usize::MAX)?.changes)
    }
}

/// What a copy knows of an ID.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Live(Values),
    Deleted,
    /// No record with this ID was ever here.
    Absent,
}

pub trait Read {
    fn state(&mut self, collection: &str, id: &str) -> Result<State>;
}

impl Read for Tx<'_> {
    fn state(&mut self, collection: &str, id: &str) -> Result<State> {
        if let Some(values) = self.get(collection, id)? {
            return Ok(State::Live(values));
        }
        // Not live, so this deletes nothing: it only says whether the ID was ever used.
        match self.delete(collection, id) {
            Ok(()) => Ok(State::Deleted),
            Err(Error::NotFound(_)) => Ok(State::Absent),
            Err(error) => Err(error),
        }
    }
}

/// One field of a `Record`: its value and the stamp of the write that set it.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub stamp: Stamp,
    pub value: Json,
}

/// A record decoded from its text. The engine works on the text itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Live(BTreeMap<String, Field>),
    Deleted,
}

/// Writes a record as text, as the top of records.rs describes it. It shares no code with the
/// engine, so the tests check one against the other.
pub fn encode(record: &Record) -> String {
    let Record::Live(fields) = record else {
        return DELETED.into();
    };
    let holding = |stamp: &Stamp| fields.values().filter(|field| field.stamp == *stamp).count();
    // The most common stamp, and the highest of several that are equally common.
    let stamps = fields.values().map(|field| &field.stamp);
    let Some(base) = stamps.max_by_key(|stamp| (holding(stamp), *stamp)) else {
        return LIVE.into();
    };
    let mut text = format!("{}.{}", base.counter, base.device);
    for (name, Field { stamp, value }) in fields {
        text += &match stamp == base {
            true => format!("\n{name} {value}"),
            false => format!("\n{name} @{}.{} {value}", stamp.counter, stamp.device),
        };
    }
    text
}

/// Reads a record from its text, which is checked as a merge checks it.
pub fn decode(text: &str) -> Result<Record> {
    records::check(text)?;
    if records::is_deleted(text) {
        return Ok(Record::Deleted);
    }
    let fields = records::stored_stamps(text)?.into_iter().map(|(name, stamp)| {
        let json = records::stored_field(text, &name).expect("a field with a stamp");
        let value = serde_json::from_str(json).expect("the text was checked");
        (name, Field { stamp, value })
    });
    Ok(Record::Live(fields.collect()))
}
