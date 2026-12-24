// A record is one entry of the file's tree (pages.rs), under a key made of its names (keys.rs). A
// record too long for one entry takes several, side by side.
//
// The tree holds nothing about this device. So two copies that hold the same records have the same
// root, whatever order the writes and merges happened in.
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as Json;

use crate::file::File;
use crate::hash::{Hash, record_hash};
use crate::pages::{Draft, ENTRY_MAX, FIRST_PART, LATER_PART, Pages, WHOLE};
use crate::query::{self, Direction, Filter, Query, Scalar};
use crate::records::{self, Stamp, Values};
use crate::{Error, Result, keys};

/// A database: collections of records in one file, or in memory. One `Db` has a file open at a
/// time. Read and write through `begin`, and bring in another copy's records with `sync` or
/// `merge`.
///
/// ```
/// use serde_json::json;
/// use starlingdb::Db;
///
/// let mut db = Db::in_memory("laptop")?;
/// let mut tx = db.begin();
/// tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false }))?;
/// tx.update("todos", "t1", json!({ "done": true }))?;
/// tx.commit()?;
/// assert_eq!(db.begin().get("todos", "t1")?.unwrap()["done"], true);
/// # Ok::<(), starlingdb::Error>(())
/// ```
pub struct Db {
    pub(crate) pages: Pages,
    device: String,
}

/// One record a query found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The record's ID.
    pub id: String,
    /// The record's fields.
    pub values: Values,
}

/// What this store knows of an ID.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The record is here, with these fields.
    Live(Values),
    /// A deleted ID can never be inserted again.
    Deleted,
    /// No record with this ID was ever here.
    Absent,
}

/// A record in its text encoding (`records::encode`), in the form another store merges. A sync may
/// send only some of the record's fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The collection the record is in.
    pub collection: String,
    /// The record's ID.
    pub id: String,
    /// The record as text: each field with its stamp, or `deleted`.
    pub record: String,
}

/// A record a merge changed in this store.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Changed {
    /// The collection the record is in.
    pub collection: String,
    /// The record's ID.
    pub id: String,
}

fn text_of(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| Error::Damaged("a record in the file is not text".into()))
}

/// Gives `each` the records with `from <= key < to`, by key and text, until it returns false.
/// Neither end may be inside a record.
pub(crate) fn each_record(pages: &Pages, from: &[u8], to: &[u8], each: &mut dyn FnMut(&[u8], &str) -> Result<bool>) -> Result<()> {
    // The key of a record in several entries, and as much of its text as was read.
    let mut long: Option<(Vec<u8>, Vec<u8>)> = None;
    pages.scan(from, to, &mut |key, value| {
        let (kind, value) = (value[0], &value[1..]);
        if kind == LATER_PART {
            long.iter_mut().for_each(|(_, text)| text.extend_from_slice(value));
            return Ok(true);
        }
        if let Some((key, text)) = long.take()
            && !each(&key, text_of(&text)?)?
        {
            return Ok(false);
        }
        if kind == WHOLE {
            return each(key, text_of(value)?);
        }
        long = Some((key.to_vec(), value[32..].to_vec()));
        Ok(true)
    })?;
    if let Some((key, text)) = long {
        each(&key, text_of(&text)?)?;
    }
    Ok(())
}

pub(crate) fn read_record(pages: &Pages, key: &[u8]) -> Result<Option<String>> {
    let mut found = None;
    each_record(pages, key, &keys::after(key), &mut |_, text| {
        found = Some(text.to_owned());
        Ok(false)
    })?;
    Ok(found)
}

fn write_record(pages: &mut Pages, key: &[u8], text: &str) -> Result<()> {
    let text = text.as_bytes();
    let room = ENTRY_MAX - key.len() - 1;
    let mut part_key = key.to_vec();
    part_key.extend([0; 4]);
    let mut number: u32 = 0;
    let mut next_key = |part_key: &mut Vec<u8>| {
        number += 1;
        part_key[key.len()..].copy_from_slice(&number.to_be_bytes());
    };
    if text.len() <= room {
        pages.set(key, Some(&[&[WHOLE], text].concat()))?;
        next_key(&mut part_key);
    } else {
        let hash = record_hash(key, text);
        let (first, rest) = text.split_at(room - hash.len());
        pages.set(key, Some(&[&[FIRST_PART], hash.as_slice(), first].concat()))?;
        next_key(&mut part_key);
        for part in rest.chunks(room - 4) {
            pages.set(&part_key, Some(&[&[LATER_PART], part].concat()))?;
            next_key(&mut part_key);
        }
    }
    // The record's text before may have had more parts.
    let mut left_over = Vec::new();
    pages.scan(&part_key, &keys::after(key), &mut |key, _| {
        left_over.push(key.to_vec());
        Ok(true)
    })?;
    left_over.iter().try_for_each(|key| pages.set(key, None))
}

impl Db {
    /// Opens the database in the file at `path`, and creates the file if there is none. See
    /// `open_file` for `device`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: impl AsRef<std::path::Path>, device: &str) -> Result<Db> {
        Db::open_file(File::open(path)?, device)
    }

    /// Opens an empty database in memory. See `open_file` for `device`.
    pub fn in_memory(device: &str) -> Result<Db> {
        Db::open_file(File::in_memory(), device)
    }

    /// Opens the database in `file`. An empty file becomes an empty database. `device` names this
    /// copy in the stamps of its writes. It must differ from every name that another copy of the
    /// file has written under. Otherwise two different writes could carry the same stamp. Keep the
    /// name the same across opens where you can, but changing it is safe.
    pub fn open_file(file: File, device: &str) -> Result<Db> {
        records::check_json_build()?;
        records::check_token(device, "device")?;
        Ok(Db {
            pages: Pages::open(file)?,
            device: device.into(),
        })
    }

    /// Opens a database held in memory from the bytes of a database file.
    ///
    /// Fails with [`Error::Damaged`] when the bytes are not a database.
    pub fn from_bytes(bytes: Vec<u8>, device: &str) -> Result<Db> {
        Db::open_file(File::from_bytes(bytes), device)
    }

    /// Gives the whole database as the bytes of a database file.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.pages.to_bytes()
    }

    /// Gives the device name this copy stamps its writes with.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// The fingerprint of the records this copy holds, or `None` if it holds none. Two copies have
    /// equal roots exactly when they hold the same records.
    pub fn root(&self) -> Option<Hash> {
        self.pages.committed_sum().fingerprint()
    }

    /// Starts a transaction. Its reads see its own writes. Nothing reaches the file until `commit`.
    pub fn begin(&mut self) -> Tx<'_> {
        Tx {
            pages: &mut self.pages,
            device: &self.device,
        }
    }

    /// Resumes a transaction where `Tx::suspend` left it. Fails if anything was committed since then.
    /// For `api`, which keeps a transaction between a binding's calls.
    #[doc(hidden)]
    pub fn resume(&mut self, suspended: Suspended) -> Result<Tx<'_>> {
        self.pages.resume(suspended.0)?;
        Ok(self.begin())
    }

    /// Lists every record in order of collection and ID, in the form another store merges. Reads the
    /// whole file.
    pub fn changes(&mut self) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        each_record(&self.pages, &[], keys::END, &mut |key, text| {
            changes.push(Change::new(key, text)?);
            Ok(true)
        })?;
        Ok(changes)
    }

    /// Merges records from another store in one commit. Returns the records changed here, in order of
    /// collection and ID. A record is listed when anything stored for it changed, even if its values
    /// did not. Refuses a record that this store could not read back.
    pub fn merge(&mut self, changes: &[Change]) -> Result<Vec<Changed>> {
        let tx = self.begin();
        // A set, because `changes` may name one record more than once.
        let mut changed = BTreeSet::new();
        for Change { collection, id, record } in changes {
            let key = keys::of_record(collection, id)?;
            records::check(record)?;
            let merged = match read_record(tx.pages, &key)? {
                Some(ours) => records::merge(&ours, record)?,
                None => Some(Cow::Borrowed(record.as_str())),
            };
            let Some(record) = merged else { continue };
            write_record(tx.pages, &key, &record)?;
            changed.insert(Changed {
                collection: collection.clone(),
                id: id.clone(),
            });
        }
        tx.commit()?;
        Ok(changed.into_iter().collect())
    }

    /// Reads the whole file and checks it. If the file is damaged, the error says where. Other calls
    /// check only what they read.
    pub fn verify(&self) -> Result<()> {
        self.pages.verify()
    }
}

impl Change {
    pub(crate) fn new(key: &[u8], text: &str) -> Result<Change> {
        let (collection, id) = keys::names(key)?;
        Ok(Change {
            collection,
            id,
            record: text.into(),
        })
    }
}

fn selects(filter: Option<&Filter>, text: &str) -> bool {
    !records::is_deleted(text) && filter.is_none_or(|filter| filter.matches(&|field| records::stored_field(text, field)))
}

/// A transaction set aside with its writes, from `Tx::suspend`.
#[doc(hidden)]
pub struct Suspended(Draft);

/// A transaction on a `Db`, from `Db::begin`. Its reads see its own writes. Nothing reaches the
/// file until `commit`, and dropping it discards what it wrote.
#[must_use = "a transaction's writes are dropped unless it is committed"]
pub struct Tx<'d> {
    pages: &'d mut Pages,
    device: &'d str,
}

impl Drop for Tx<'_> {
    fn drop(&mut self) {
        self.pages.discard();
    }
}

impl Tx<'_> {
    /// Creates a record from a JSON object. Fails with `Error::Exists` for an ID that is in use,
    /// and with `Error::Deleted` for one that was deleted.
    pub fn insert(&mut self, collection: &str, id: &str, values: Json) -> Result<()> {
        match self.read(collection, id)? {
            Some(text) if records::is_deleted(&text) => Err(Error::Deleted(format!(
                "{collection}/{id} was deleted; a deleted ID is never used again"
            ))),
            Some(_) => Err(Error::Exists(format!("{collection}/{id} already exists"))),
            None => self.write(collection, id, records::LIVE, values),
        }
    }

    /// Sets the fields of a JSON object on a live record, leaving its other fields alone. Fails
    /// with `Error::NotFound` for a record that this store has never held, and with
    /// `Error::Deleted` for one that was deleted.
    pub fn update(&mut self, collection: &str, id: &str, patch: Json) -> Result<()> {
        match self.read(collection, id)? {
            Some(text) if records::is_deleted(&text) => Err(Error::Deleted(format!("{collection}/{id} was deleted"))),
            Some(text) => self.write(collection, id, &text, patch),
            None => Err(Error::NotFound(format!("{collection}/{id} does not exist"))),
        }
    }

    /// Deletes a live record and retires its ID. Deleting a deleted record changes nothing, so a
    /// delete is safe to repeat. Fails with `Error::NotFound` for a record that this store has
    /// never held, so that a mistyped ID does not retire an ID by accident.
    pub fn delete(&mut self, collection: &str, id: &str) -> Result<()> {
        match self.read(collection, id)? {
            Some(text) if records::is_deleted(&text) => Ok(()),
            Some(_) => write_record(self.pages, &keys::of_record(collection, id)?, records::DELETED),
            None => Err(Error::NotFound(format!("{collection}/{id} does not exist"))),
        }
    }

    fn read(&self, collection: &str, id: &str) -> Result<Option<String>> {
        read_record(self.pages, &keys::of_record(collection, id)?)
    }

    fn write(&mut self, collection: &str, id: &str, text: &str, patch: Json) -> Result<()> {
        let Json::Object(patch) = patch else {
            return Err(Error::Invalid(format!("a record's values must be a JSON object, not {patch}")));
        };
        for name in patch.keys() {
            records::check_token(name, "field name")?;
        }
        let record = records::patched(text, &patch, self.device).map_err(|error| match error {
            Error::Invalid(problem) => Error::Invalid(format!("{collection}/{id}: {problem}")),
            other => other,
        })?;
        write_record(self.pages, &keys::of_record(collection, id)?, &record)
    }

    /// Returns the record's values, or `None` for a missing or deleted record.
    pub fn get(&mut self, collection: &str, id: &str) -> Result<Option<Values>> {
        Ok(match self.state(collection, id)? {
            State::Live(values) => Some(values),
            State::Deleted | State::Absent => None,
        })
    }

    /// `get`, with the values as the JSON text of an object, copied from the record as it is
    /// stored. For `api`.
    #[doc(hidden)]
    pub fn get_json(&mut self, collection: &str, id: &str) -> Result<Option<String>> {
        match self.read(collection, id)? {
            Some(text) if !records::is_deleted(&text) => {
                let mut out = Vec::with_capacity(text.len() + 16);
                records::write_values_json(&text, &mut out)?;
                Ok(Some(
                    String::from_utf8(out).expect("a record's text and the JSON around it are UTF-8"),
                ))
            }
            _ => Ok(None),
        }
    }

    /// Says whether a record is live, deleted, or was never here.
    pub fn state(&mut self, collection: &str, id: &str) -> Result<State> {
        Ok(match self.read(collection, id)? {
            None => State::Absent,
            Some(text) if records::is_deleted(&text) => State::Deleted,
            Some(text) => State::Live(records::stored_values(&text)?),
        })
    }

    /// Returns the stamp of each field, or `None` if the record is missing or deleted.
    pub fn stamps(&mut self, collection: &str, id: &str) -> Result<Option<BTreeMap<String, Stamp>>> {
        match self.read(collection, id)? {
            Some(text) if !records::is_deleted(&text) => Ok(Some(records::stored_stamps(&text)?)),
            _ => Ok(None),
        }
    }

    /// Gives `each` the collection's records, deleted ones included, in ID order, until it returns
    /// false. `each` takes a record's key and its text.
    fn each(&self, collection: &str, each: &mut dyn FnMut(&[u8], &str) -> Result<bool>) -> Result<()> {
        let start = keys::of_collection(collection)?;
        each_record(self.pages, &start, &keys::after(&start), each)
    }

    /// The IDs of the collection's deleted records, in order, up to `limit` of them.
    pub fn deleted_ids(&mut self, collection: &str, limit: Option<usize>) -> Result<Vec<String>> {
        let limit = limit.unwrap_or(usize::MAX);
        let mut ids = Vec::new();
        self.each(collection, &mut |key, text| {
            if ids.len() < limit && records::is_deleted(text) {
                ids.push(keys::names(key)?.1);
            }
            Ok(ids.len() < limit)
        })?;
        Ok(ids)
    }

    /// Runs a query over the whole collection. It parses only the fields the query names and builds
    /// only the records it returns. Without an order, the scan stops at the limit.
    pub fn query(&mut self, collection: &str, query: &Query) -> Result<Vec<Found>> {
        let rows = self.select(collection, query)?;
        rows.into_iter()
            .map(|(id, text)| {
                Ok(Found {
                    id,
                    values: records::stored_values(&text)?,
                })
            })
            .collect()
    }

    /// `query`, as the JSON text of `[{ "id": …, "values": { … } }]`. Each field's JSON is copied
    /// from the record as it is stored, so no value is parsed. For `api`.
    #[doc(hidden)]
    pub fn query_json(&mut self, collection: &str, query: &Query) -> Result<String> {
        let rows = self.select(collection, query)?;
        let mut out = Vec::with_capacity(rows.iter().map(|(_, text)| text.len() + 32).sum::<usize>() + 2);
        out.push(b'[');
        for (i, (id, text)) in rows.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            out.extend_from_slice(b"{\"id\":");
            records::write_json_string(id, &mut out);
            out.extend_from_slice(b",\"values\":");
            records::write_values_json(text, &mut out)?;
            out.push(b'}');
        }
        out.push(b']');
        Ok(String::from_utf8(out).expect("the record texts and the JSON around them are UTF-8"))
    }

    /// The records `query` gives, in its order: each one's ID and stored text.
    fn select(&self, collection: &str, query: &Query) -> Result<Vec<(String, String)>> {
        let limit = query.limit.unwrap_or(usize::MAX);
        let orders = &query.order_by;
        if orders.is_empty() {
            let mut rows = Vec::new();
            let mut to_skip = query.offset;
            self.each(collection, &mut |key, text| {
                if rows.len() < limit && selects(query.filter.as_ref(), text) {
                    if to_skip == 0 {
                        rows.push((keys::names(key)?.1, text.to_owned()));
                    }
                    to_skip = to_skip.saturating_sub(1);
                }
                Ok(rows.len() < limit)
            })?;
            return Ok(rows);
        }
        let mut sortable = Vec::new();
        self.each(collection, &mut |key, text| {
            if selects(query.filter.as_ref(), text)
                && let Some(values) = query::sort_values(orders, &|field| records::stored_field(text, field))
            {
                sortable.push((values, keys::names(key)?.1, text.to_owned()));
            }
            Ok(true)
        })?;
        let by_id = orders.last().map_or(Direction::Asc, |order| order.direction);
        type Row = (Vec<Scalar>, String, String);
        let compare =
            |(a, id_a, _): &Row, (b, id_b, _): &Row| query::compare_sort_values(orders, a, b).then_with(|| by_id.apply(id_a.cmp(id_b)));
        // Only `offset..offset + limit` of the order is returned. So split that page from the rows
        // before and after it, and sort only the page.
        let end = query.offset.saturating_add(limit).min(sortable.len());
        let start = query.offset.min(end);
        if end < sortable.len() {
            sortable.select_nth_unstable_by(end, compare);
            sortable.truncate(end);
        }
        if 0 < start && start < end {
            sortable.select_nth_unstable_by(start, compare);
        }
        sortable[start..].sort_unstable_by(compare);
        Ok(sortable.drain(start..).map(|(_, id, text)| (id, text)).collect())
    }

    /// Counts the records that match `query`, ignoring its offset and limit. Like `query`, an order
    /// leaves out records unless they hold a single value in each of its fields.
    pub fn count(&mut self, collection: &str, query: &Query) -> Result<usize> {
        let mut count = 0;
        self.each(collection, &mut |_, text| {
            let sorts = query::sort_values(&query.order_by, &|field| records::stored_field(text, field)).is_some();
            count += usize::from(sorts && selects(query.filter.as_ref(), text));
            Ok(true)
        })?;
        Ok(count)
    }

    /// Counts how many matching live records hold each value of `field`. Records without a single
    /// value in it (missing, an array or an object) count under `None`. So the counts add up to the
    /// number of matches.
    pub fn count_by(&mut self, collection: &str, field: &str, filter: Option<&Filter>) -> Result<BTreeMap<Option<Scalar>, usize>> {
        let mut counts = BTreeMap::new();
        self.each(collection, &mut |_, text| {
            if selects(filter, text) {
                *counts
                    .entry(records::stored_field(text, field).and_then(Scalar::parse))
                    .or_default() += 1;
            }
            Ok(true)
        })?;
        Ok(counts)
    }

    /// Lists, in order, the names of all collections that anything was ever written to. This
    /// includes collections whose records are all deleted. Reads one path of the tree per
    /// collection, not the records.
    pub fn collections(&mut self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut from = Vec::new();
        loop {
            let mut found = None;
            each_record(self.pages, &from, keys::END, &mut |key, _| {
                found = Some(keys::names(key)?.0);
                Ok(false)
            })?;
            let Some(collection) = found else { return Ok(names) };
            from = keys::after(&keys::of_collection(&collection)?);
            names.push(collection);
        }
    }

    /// Releases the database and keeps the writes for `Db::resume`. Dropping the result discards
    /// the writes. For `api`, which keeps a transaction between a binding's calls.
    #[doc(hidden)]
    pub fn suspend(self) -> Suspended {
        Suspended(self.pages.suspend())
    }

    /// Commits the transaction. Writes nothing if the transaction changed nothing.
    pub fn commit(self) -> Result<()> {
        self.pages.commit()
    }
}
