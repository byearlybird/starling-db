// Collections of records in a slot store: local writes, queries, and merging with another store.
//
// A merge keeps, for each field of each record, whichever copy's write wins by the rule in
// records.rs. The tree stores nothing about this device. So two stores that have merged each
// other's records hold the same tree and the same root hash, whatever order the writes and merges
// happened in.
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use serde_json::Value as Json;

use crate::file::File;
use crate::hash::Hash;
use crate::mst::{self, Node, Pointer};
use crate::query::{self, Direction, Filter, Query, Scalar};
use crate::records::{self, Record, Stamp, Values};
use crate::slots::{SlotStore, Suspended, Transaction};
use crate::{Error, Result};

pub struct Db {
    store: SlotStore,
    device: String,
}

/// A live record as reads return it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub values: Values,
}

/// What this store knows of an ID.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Live(Values),
    /// A deleted ID can never be inserted again.
    Deleted,
    Absent,
}

/// A record as another store needs it to merge, in its text encoding. `records::encode` writes
/// one and `records::decode` reads it. A sync also sends a record as only the fields the other
/// copy lacks.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub collection: String,
    pub id: String,
    pub record: String,
}

/// A record a merge changed in this store.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Changed {
    pub collection: String,
    pub id: String,
}

/// A record that differs between two sets of records; `None` where a set lacks it.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordDiff {
    pub collection: String,
    pub id: String,
    pub before: Option<Record>,
    pub after: Option<Record>,
}

/// A stored key's collection and ID; a key that is neither is damage.
fn split_key(key: &str) -> Result<(&str, &str)> {
    records::parse_record_key(key).ok_or_else(|| Error::Damaged(format!("{key:?} is not a record key")))
}

/// What a merge stores in the place of `ours` once `theirs`, a record from another store, is
/// merged in: `None` to leave it as it is. Refuses a text this store could not read back.
fn merged<'a>(ours: Option<&str>, theirs: &'a str) -> Result<Option<Cow<'a, str>>> {
    records::check(theirs)?;
    match ours {
        Some(ours) => records::merge(ours, theirs),
        None => Ok(Some(Cow::Borrowed(theirs))),
    }
}

impl Db {
    /// Opens the database in the file at `path`, creating it if there is none. See `open_file`
    /// for `device`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: impl AsRef<std::path::Path>, device: &str) -> Result<Db> {
        Db::open_file(File::open(path)?, device)
    }

    /// An empty database in memory, gone when it is dropped: for tests, demos and copies that need
    /// not outlive the process. See `open_file` for `device`.
    pub fn in_memory(device: &str) -> Result<Db> {
        Db::open_file(File::in_memory(), device)
    }

    /// Opens the database in `file`; an empty file becomes an empty database. `device` names this
    /// copy in the stamps of its writes. It must differ from every name another copy of the file
    /// has written under, or two different writes could carry the same stamp. It need not stay the
    /// same across opens: a name never used before is always safe, as a write's counter is above
    /// every stamp its record holds.
    pub fn open_file(file: File, device: &str) -> Result<Db> {
        records::check_token(device, "device")?;
        Ok(Db {
            store: SlotStore::open_file(file)?,
            device: device.into(),
        })
    }

    /// A database in memory that starts as `bytes`: a database file's contents, or what `to_bytes`
    /// returned. Changing the copy leaves the source of the bytes untouched.
    pub fn from_bytes(bytes: Vec<u8>, device: &str) -> Result<Db> {
        Db::open_file(File::from_bytes(bytes), device)
    }

    /// The database's whole file: to save elsewhere, or to open with `from_bytes`.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.store.to_bytes()
    }

    /// How large the database's file is.
    pub fn size_bytes(&self) -> Result<u64> {
        self.store.size_bytes()
    }

    /// The name this copy stamps its writes with.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// Equal for two stores exactly when they hold the same records.
    pub fn root(&self) -> Option<Hash> {
        self.store.root()
    }

    /// Reads see the transaction's own writes; nothing reaches the file until `commit`.
    pub fn begin(&mut self) -> Tx<'_> {
        Tx {
            tx: self.store.begin(),
            device: &self.device,
        }
    }

    /// Takes up a transaction where `Tx::suspend` left it. Refused if anything was committed since.
    pub fn resume(&mut self, suspended: Suspended) -> Result<Tx<'_>> {
        Ok(Tx {
            tx: self.store.resume(suspended)?,
            device: &self.device,
        })
    }

    /// Merges in every record of `other` that differs from this store's, in one commit. It reads
    /// only the parts of the two trees that differ. It leaves `other` unchanged. Merge the other way
    /// too, and both hold the same records.
    ///
    /// Returns the records it changed here, in key order, for the app to read again. It lists a
    /// record when anything stored for it changed. Rarely, the record's values stay the same.
    pub fn merge_from(&mut self, other: &mut Db) -> Result<Vec<Changed>> {
        let differences = self.store.diff_to(&mut other.store)?;
        let mut tx = self.store.begin();
        let mut changed = Vec::new();
        for difference in differences {
            // A record only this store holds has nothing to merge in.
            let Some(theirs) = difference.after else { continue };
            let (collection, id) = split_key(&difference.key)?;
            let Some(record) = merged(difference.before.as_deref(), &theirs)? else {
                continue;
            };
            tx.put(&difference.key, &record)?;
            changed.push(Changed {
                collection: collection.into(),
                id: id.into(),
            });
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Every record this store and `other` hold differently, in key order: `before` is this
    /// store's and `after` is `other`'s. Like `merge_from`, it reads only the parts of the two
    /// trees that differ, and changes neither store.
    pub fn diff(&mut self, other: &mut Db) -> Result<Vec<RecordDiff>> {
        self.store
            .diff_to(&mut other.store)?
            .into_iter()
            .map(|difference| {
                let (collection, id) = split_key(&difference.key)?;
                Ok(RecordDiff {
                    collection: collection.into(),
                    id: id.into(),
                    before: difference.before.map(|text| records::decode(&text)).transpose()?,
                    after: difference.after.map(|text| records::decode(&text)).transpose()?,
                })
            })
            .collect()
    }

    /// Every record, in key order, as another store needs them to merge: for a backup, or to check
    /// one copy against another. It reads the whole tree.
    pub fn changes(&mut self) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        self.changes_after(None, &mut |change| {
            changes.push(change);
            Ok(true)
        })?;
        Ok(changes)
    }

    /// One record as another store needs it to merge, in its text encoding: `None` if this store
    /// has never held it. A deleted record is the change that deletes it.
    pub fn change(&mut self, collection: &str, id: &str) -> Result<Option<Change>> {
        self.change_at(&records::record_key(collection, id)?)
    }

    /// Every node of the tree the records are held in, by hash. See `sync.rs`.
    pub(crate) fn node_pointers(&mut self) -> Result<HashMap<Hash, Pointer>> {
        self.store.node_pointers()
    }

    /// The node at `pointer`, as another copy needs it to compare trees. See `sync.rs`.
    pub(crate) fn summary(&mut self, pointer: &Pointer) -> Result<String> {
        self.store.summary(pointer)
    }

    /// The keys whose records differ between this tree and another copy's. See `SlotStore::diff_remote`.
    pub(crate) fn diff_remote(
        &mut self,
        local: &HashMap<Hash, Pointer>,
        remote_root: Option<Hash>,
        fetched: &HashMap<Hash, Rc<Node>>,
    ) -> Result<Vec<mst::Difference>> {
        self.store.diff_remote(local, remote_root, fetched)
    }

    /// The record stored under the tree key `key`, as another store needs it to merge.
    pub(crate) fn change_at(&mut self, key: &str) -> Result<Option<Change>> {
        let text = self.store.begin().get(key)?;
        text.map(|text| change_from(key, &text)).transpose()
    }

    /// The records after the tree key `after`, or from the first if `None`, in key order,
    /// as another store needs them to merge. `take` is asked of each in turn, and the walk stops at
    /// the first it refuses, which is left out. Returns whether the walk reached the end.
    pub(crate) fn changes_after(&mut self, after: Option<&str>, take: &mut dyn FnMut(Change) -> Result<bool>) -> Result<bool> {
        let mut tx = self.store.begin();
        let mut cursor = tx.cursor(after, None);
        while let Some((key, text)) = tx.next(&mut cursor)? {
            if Some(&*key) == after {
                continue;
            }
            if !take(change_from(&key, &text)?)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Merges records from another store in one commit: any order, any number of times, the result
    /// is the same. Returns the records it changed here, as `merge_from` does.
    pub fn merge(&mut self, changes: &[Change]) -> Result<Vec<Changed>> {
        let mut tx = self.store.begin();
        // A set, as `changes` may name one record more than once.
        let mut changed = BTreeSet::new();
        for Change { collection, id, record } in changes {
            let key = records::record_key(collection, id)?;
            let ours = tx.get(&key)?;
            let Some(record) = merged(ours.as_deref(), record)? else {
                continue;
            };
            tx.put(&key, &record)?;
            changed.insert(Changed {
                collection: collection.clone(),
                id: id.clone(),
            });
        }
        tx.commit()?;
        Ok(changed.into_iter().collect())
    }

    /// Reads the whole file's records and checks them against their hashes: an error
    /// says where the file is damaged. Other calls check only what they read, the first time they read it.
    pub fn verify(&self) -> Result<()> {
        self.store.verify()
    }

    pub fn close(self) -> Result<()> {
        self.store.close()
    }
}

/// A walk over one collection's records, deleted ones included, in ID order.
struct Scan {
    cursor: mst::Cursor,
    /// Where the ID starts in each key.
    id_start: usize,
}

impl Scan {
    fn found(&self, key: &str, text: &str) -> Result<Found> {
        Ok(Found {
            id: key[self.id_start..].into(),
            values: records::stored_values(text)?,
        })
    }
}

/// Whether a stored record is live and matches.
fn selects(filter: Option<&Filter>, text: &str) -> bool {
    !records::is_deleted(text) && filter.is_none_or(|filter| filter.matches(&|field| records::stored_field(text, field)))
}

fn change_from(key: &str, text: &str) -> Result<Change> {
    let (collection, id) = split_key(key)?;
    Ok(Change {
        collection: collection.into(),
        id: id.into(),
        record: text.into(),
    })
}

pub struct Tx<'d> {
    tx: Transaction<'d>,
    device: &'d str,
}

impl Tx<'_> {
    /// One write as the JavaScript API and the command line take it:
    /// `{ op: "insert" | "update", collection, id, values }` or `{ op: "delete", collection, id }`.
    pub fn apply(&mut self, write: &Json) -> Result<()> {
        let text = |name: &str| {
            write[name]
                .as_str()
                .ok_or_else(|| Error::Invalid(format!("a write needs a string `{name}`: {write}")))
        };
        let (collection, id) = (text("collection")?, text("id")?);
        match text("op")? {
            "insert" => self.insert(collection, id, write["values"].clone()),
            "update" => self.update(collection, id, write["values"].clone()),
            "delete" => self.delete(collection, id),
            op => Err(Error::Invalid(format!("unknown write op {op:?}; it is insert, update or delete"))),
        }
    }

    /// Creates a record from a JSON object. An ID already in use, or deleted, is refused.
    pub fn insert(&mut self, collection: &str, id: &str, values: Json) -> Result<()> {
        let key = records::record_key(collection, id)?;
        match self.tx.get(&key)? {
            Some(text) if records::is_deleted(&text) => {
                return Err(Error::Invalid(format!("{key} was deleted; a deleted ID is never used again")));
            }
            Some(_) => return Err(Error::Invalid(format!("{key} already exists"))),
            None => {}
        }
        self.write(&key, records::LIVE, values)
    }

    /// Sets the fields of a JSON object on a live record, leaving its other fields alone. When two
    /// stores update different fields of one record, merging keeps both.
    pub fn update(&mut self, collection: &str, id: &str, patch: Json) -> Result<()> {
        let key = records::record_key(collection, id)?;
        let text = match self.tx.get(&key)? {
            Some(text) if records::is_deleted(&text) => return Err(Error::Invalid(format!("{key} was deleted"))),
            Some(text) => text,
            None => return Err(Error::Invalid(format!("{key} does not exist"))),
        };
        self.write(&key, &text, patch)
    }

    /// Deletes the record and retires its ID, whether or not this store holds the record yet.
    pub fn delete(&mut self, collection: &str, id: &str) -> Result<()> {
        let key = records::record_key(collection, id)?;
        self.tx.put(&key, records::DELETED)
    }

    /// Stores the record `text` with the fields of `patch` set on it, stamped as this device's write.
    fn write(&mut self, key: &str, text: &str, patch: Json) -> Result<()> {
        let Json::Object(patch) = patch else {
            return Err(Error::Invalid(format!("a record's values must be a JSON object, not {patch}")));
        };
        for name in patch.keys() {
            records::check_token(name, "field name")?;
        }
        let record = records::patched(text, &patch, self.device).map_err(|error| match error {
            Error::Invalid(problem) => Error::Invalid(format!("{key}: {problem}")),
            other => other,
        })?;
        self.tx.put(key, &record)
    }

    /// `None` for a missing or deleted record.
    pub fn get(&mut self, collection: &str, id: &str) -> Result<Option<Values>> {
        Ok(match self.state(collection, id)? {
            State::Live(values) => Some(values),
            State::Deleted | State::Absent => None,
        })
    }

    pub fn state(&mut self, collection: &str, id: &str) -> Result<State> {
        Ok(match self.tx.get(&records::record_key(collection, id)?)? {
            None => State::Absent,
            Some(text) if records::is_deleted(&text) => State::Deleted,
            Some(text) => State::Live(records::stored_values(&text)?),
        })
    }

    /// The stamp each field of a live record was last written at; `None` if the record is missing
    /// or deleted. A stamp is a counter and the device that wrote: what a merge compares.
    pub fn stamps(&mut self, collection: &str, id: &str) -> Result<Option<BTreeMap<String, Stamp>>> {
        match self.tx.get(&records::record_key(collection, id)?)? {
            Some(text) if !records::is_deleted(&text) => Ok(Some(records::stored_stamps(&text)?)),
            _ => Ok(None),
        }
    }

    /// The IDs of the collection's deleted records, in order, up to `limit` of them. Queries
    /// leave these out; a deleted record holds nothing to filter or sort by.
    pub fn deleted_ids(&mut self, collection: &str, limit: Option<usize>) -> Result<Vec<String>> {
        let mut scan = self.scan(collection)?;
        let limit = limit.unwrap_or(usize::MAX);
        let mut ids = Vec::new();
        while ids.len() < limit
            && let Some((key, text)) = self.tx.next(&mut scan.cursor)?
        {
            if records::is_deleted(&text) {
                ids.push(key[scan.id_start..].to_owned());
            }
        }
        Ok(ids)
    }

    /// The collection's live records that match, in the query's order, after its offset and up to
    /// its limit. It walks the whole collection and reads only the fields the query names. It builds
    /// only the records it returns. Without an order, it stops walking at the limit.
    pub fn query(&mut self, collection: &str, query: &Query) -> Result<Vec<Found>> {
        let mut scan = self.scan(collection)?;
        let limit = query.limit.unwrap_or(usize::MAX);
        let mut found = Vec::new();
        let orders = &query.order_by;
        if orders.is_empty() {
            let mut to_skip = query.offset;
            while found.len() < limit
                && let Some((key, text)) = self.tx.next(&mut scan.cursor)?
            {
                if !selects(query.filter.as_ref(), &text) {
                    continue;
                }
                if to_skip > 0 {
                    to_skip -= 1;
                    continue;
                }
                found.push(scan.found(&key, &text)?);
            }
            return Ok(found);
        }
        // Each match as its sort values, key and text; keys sort as IDs do within a collection.
        let mut sortable = Vec::new();
        while let Some((key, text)) = self.tx.next(&mut scan.cursor)? {
            if selects(query.filter.as_ref(), &text)
                && let Some(values) = query::sort_values(orders, &|field| records::stored_field(&text, field))
            {
                sortable.push((values, key, text));
            }
        }
        let by_id = orders.last().map_or(Direction::Asc, |order| order.direction);
        sortable.sort_unstable_by(|(a, key_a, _), (b, key_b, _)| {
            query::compare_sort_values(orders, a, b).then_with(|| by_id.apply(key_a.cmp(key_b)))
        });
        for (_, key, text) in sortable.into_iter().skip(query.offset).take(limit) {
            found.push(scan.found(&key, &text)?);
        }
        Ok(found)
    }

    /// How many records the query matches, whatever its offset and limit: the total a paged table
    /// shows. Like `query`, an order leaves out records without a single value in each of its
    /// fields. It builds no records.
    pub fn count(&mut self, collection: &str, query: &Query) -> Result<usize> {
        let mut scan = self.scan(collection)?;
        let mut count = 0;
        while let Some((_, text)) = self.tx.next(&mut scan.cursor)? {
            let sorts = query::sort_values(&query.order_by, &|field| records::stored_field(&text, field)).is_some();
            if sorts && selects(query.filter.as_ref(), &text) {
                count += 1;
            }
        }
        Ok(count)
    }

    /// How many matching live records hold each value of `field`. Records without a single value
    /// in it (missing it, or holding an array or object) count under `None`; sorting leaves these
    /// same records out. So the counts sum to the number of matches. It builds no records.
    pub fn count_by(&mut self, collection: &str, field: &str, filter: Option<&Filter>) -> Result<BTreeMap<Option<Scalar>, usize>> {
        let mut scan = self.scan(collection)?;
        let mut counts = BTreeMap::new();
        while let Some((_, text)) = self.tx.next(&mut scan.cursor)? {
            if selects(filter, &text) {
                *counts
                    .entry(records::stored_field(&text, field).and_then(Scalar::parse))
                    .or_default() += 1;
            }
        }
        Ok(counts)
    }

    /// The names of the collections anything was ever written to, in order. One whose records
    /// have all been deleted is still among them, as a deleted record stays in the file. This
    /// reads one path of the tree for each collection, not the records.
    pub fn collections(&mut self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut lower: Option<String> = None;
        loop {
            let mut cursor = self.tx.cursor(lower.as_deref(), None);
            let Some((key, _)) = self.tx.next(&mut cursor)? else { break };
            let (collection, _) = records::parse_record_key(&key).ok_or_else(|| Error::Damaged(format!("{key:?} is not a record key")))?;
            names.push(collection.to_owned());
            // "0" is the character after "/", so `<collection>0` is the first key past the collection.
            lower = Some(format!("{collection}0"));
        }
        // Keys order "a.b/1" before "a/1", which is not the order of the names.
        names.sort();
        Ok(names)
    }

    fn scan(&self, collection: &str) -> Result<Scan> {
        let prefix = records::record_key(collection, "0")?;
        let prefix = &prefix[..prefix.len() - 1];
        // "0" is the character after "/", so `<collection>0` is the first key past the collection.
        let end = format!("{collection}0");
        Ok(Scan {
            cursor: self.tx.cursor(Some(prefix), Some(&end)),
            id_start: prefix.len(),
        })
    }

    /// Sets the transaction aside, writes and all, releasing the database; `Db::resume` takes it up
    /// again. Dropping the result discards the transaction.
    pub fn suspend(self) -> Suspended {
        self.tx.suspend()
    }

    /// Writes nothing if the transaction changed nothing.
    pub fn commit(self) -> Result<()> {
        self.tx.commit()
    }
}
