// The tree holds nothing about this device. So two stores that hold the same records hold the same
// tree and root hash, whatever order the writes and merges happened in.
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

/// A record in its text encoding (`records::encode`), in the form another store merges. A sync may
/// send only some of the record's fields.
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

/// A record that differs between two sets of records. `before` or `after` is `None` where that set
/// lacks the record.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordDiff {
    pub collection: String,
    pub id: String,
    pub before: Option<Record>,
    pub after: Option<Record>,
}

/// Splits a stored key into its collection and ID. A key that does not split this way means the
/// file is damaged.
fn split_key(key: &str) -> Result<(&str, &str)> {
    records::parse_record_key(key).ok_or_else(|| Error::Damaged(format!("{key:?} is not a record key")))
}

/// Returns what a merge stores in place of `ours` after it merges in `theirs`, a record from another
/// store. Returns `None` to leave `ours` as it is. Refuses a text that this store could not read back.
fn merged<'a>(ours: Option<&str>, theirs: &'a str) -> Result<Option<Cow<'a, str>>> {
    records::check(theirs)?;
    match ours {
        Some(ours) => records::merge(ours, theirs),
        None => Ok(Some(Cow::Borrowed(theirs))),
    }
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
        records::check_token(device, "device")?;
        Ok(Db {
            store: SlotStore::open_file(file)?,
            device: device.into(),
        })
    }

    pub fn from_bytes(bytes: Vec<u8>, device: &str) -> Result<Db> {
        Db::open_file(File::from_bytes(bytes), device)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.store.to_bytes()
    }

    pub fn size_bytes(&self) -> Result<u64> {
        self.store.size_bytes()
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    /// The root hash of the store's tree. Two stores have equal roots exactly when they hold the
    /// same records.
    pub fn root(&self) -> Option<Hash> {
        self.store.root()
    }

    /// Starts a transaction. Its reads see its own writes. Nothing reaches the file until `commit`.
    pub fn begin(&mut self) -> Tx<'_> {
        Tx {
            tx: self.store.begin(),
            device: &self.device,
        }
    }

    /// Resumes a transaction where `Tx::suspend` left it. Fails if anything was committed since then.
    pub fn resume(&mut self, suspended: Suspended) -> Result<Tx<'_>> {
        Ok(Tx {
            tx: self.store.resume(suspended)?,
            device: &self.device,
        })
    }

    /// Merges in every record of `other` that differs from this store's, in one commit. It reads
    /// only the parts of the trees that differ, and leaves `other` unchanged. Returns the records
    /// changed here, in key order. A record is listed when anything stored for it changed, even if
    /// its values did not.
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

    /// Lists every record that this store and `other` hold differently, in key order. `before` is
    /// this store's version and `after` is `other`'s. Like `merge_from`, it reads only the parts of
    /// the two trees that differ. It changes neither store.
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

    /// Lists every record in key order, in the form another store merges. Reads the whole tree.
    pub fn changes(&mut self) -> Result<Vec<Change>> {
        let mut changes = Vec::new();
        self.changes_after(None, &mut |change| {
            changes.push(change);
            Ok(true)
        })?;
        Ok(changes)
    }

    /// One record in its text encoding, in the form another store needs to merge it. `None` if this
    /// store has never held the record. For a deleted record, this is the change that deletes it.
    pub fn change(&mut self, collection: &str, id: &str) -> Result<Option<Change>> {
        self.change_at(&records::record_key(collection, id)?)
    }

    pub(crate) fn node_pointers(&mut self) -> Result<HashMap<Hash, Pointer>> {
        self.store.node_pointers()
    }

    pub(crate) fn summary(&mut self, pointer: &Pointer) -> Result<String> {
        self.store.summary(pointer)
    }

    pub(crate) fn diff_remote(
        &mut self,
        local: &HashMap<Hash, Pointer>,
        remote_root: Option<Hash>,
        fetched: &HashMap<Hash, Rc<Node>>,
    ) -> Result<Vec<mst::Difference>> {
        self.store.diff_remote(local, remote_root, fetched)
    }

    pub(crate) fn change_at(&mut self, key: &str) -> Result<Option<Change>> {
        let text = self.store.begin().get(key)?;
        text.map(|text| change_from(key, &text)).transpose()
    }

    /// Walks the records after the key `after` (exclusive), in key order. The walk stops at the
    /// first record that `take` refuses, and leaves that record out. Returns whether the walk
    /// reached the end.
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

    /// Merges records from another store in one commit. Returns the records changed here, as
    /// `merge_from` does.
    pub fn merge(&mut self, changes: &[Change]) -> Result<Vec<Changed>> {
        let mut tx = self.store.begin();
        // A set, because `changes` may name one record more than once.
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

    /// Checks the whole file against its hashes. If the file is damaged, the error says where. Other
    /// calls check only what they read, the first time they read it.
    pub fn verify(&self) -> Result<()> {
        self.store.verify()
    }

    /// Closes the database. A commit's last write is synced only by the next commit or by `close`.
    /// So a `Db` dropped without `close` can lose its last commit to an OS crash or power loss.
    pub fn close(self) -> Result<()> {
        self.store.close()
    }
}

/// A walk over one collection's records, deleted ones included, in ID order.
struct Scan {
    cursor: mst::Cursor,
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
    /// Applies one write in the form the JavaScript API and the command line take:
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

    /// Creates a record from a JSON object. Refuses an ID that is already in use or was deleted.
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

    /// Sets the fields of a JSON object on a live record, leaving its other fields alone.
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

    /// Returns the record's values, or `None` for a missing or deleted record.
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

    /// Returns the stamp of each field, or `None` if the record is missing or deleted.
    pub fn stamps(&mut self, collection: &str, id: &str) -> Result<Option<BTreeMap<String, Stamp>>> {
        match self.tx.get(&records::record_key(collection, id)?)? {
            Some(text) if !records::is_deleted(&text) => Ok(Some(records::stored_stamps(&text)?)),
            _ => Ok(None),
        }
    }

    /// The IDs of the collection's deleted records, in order, up to `limit` of them.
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

    /// Runs a query over the whole collection. It parses only the fields the query names and builds
    /// only the records it returns. Without an order, the scan stops at the limit.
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
        // Within a collection, keys sort as IDs do.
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

    /// Counts the records that match `query`, ignoring its offset and limit. Like `query`, an order
    /// leaves out records unless they hold a single value in each of its fields.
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

    /// Counts how many matching live records hold each value of `field`. Records without a single
    /// value in it (missing, an array or an object) count under `None`. So the counts add up to the
    /// number of matches.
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

    /// Lists, in order, the names of all collections that anything was ever written to. This
    /// includes collections whose records are all deleted. Reads one path of the tree per
    /// collection, not the records.
    pub fn collections(&mut self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let mut lower: Option<String> = None;
        loop {
            let mut cursor = self.tx.cursor(lower.as_deref(), None);
            let Some((key, _)) = self.tx.next(&mut cursor)? else { break };
            let (collection, _) = split_key(&key)?;
            names.push(collection.to_owned());
            // "0" is the character after "/". So `<collection>0` is the first key past the collection.
            lower = Some(format!("{collection}0"));
        }
        // Keys put "a.b/1" before "a/1", but the names sort "a" before "a.b".
        names.sort();
        Ok(names)
    }

    fn scan(&self, collection: &str) -> Result<Scan> {
        // A placeholder ID lets `record_key` check the collection name. Dropping the ID leaves
        // `<collection>/`.
        let prefix = records::record_key(collection, "0")?;
        let prefix = &prefix[..prefix.len() - 1];
        // "0" is the character after "/". So `<collection>0` is the first key past the collection.
        let end = format!("{collection}0");
        Ok(Scan {
            cursor: self.tx.cursor(Some(prefix), Some(&end)),
            id_start: prefix.len(),
        })
    }

    /// Releases the database and keeps the writes for `Db::resume`. Dropping the result discards
    /// the writes.
    pub fn suspend(self) -> Suspended {
        self.tx.suspend()
    }

    /// Commits the transaction. Writes nothing if the transaction changed nothing.
    pub fn commit(self) -> Result<()> {
        self.tx.commit()
    }
}
