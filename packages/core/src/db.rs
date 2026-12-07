// The tree holds nothing about this device. So two stores that hold the same records hold the same
// tree and root hash, whatever order the writes and merges happened in.
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value as Json, json};

use crate::file::File;
use crate::hash::Hash;
use crate::mst::{self, Node, Pointer};
use crate::query::{self, Direction, Filter, Query, Scalar};
use crate::records::{self, Record, Stamp, Values};
use crate::slots::{SlotStore, Suspended, Transaction};
use crate::{Error, Result};

/// A database: collections of records in one file, or in memory. One `Db` has a file open at a
/// time. Read and write through `begin`, and bring in another copy's records with `merge_from`,
/// `merge` or `sync`.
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
/// db.close()?;
/// # Ok::<(), starlingdb::Error>(())
/// ```
pub struct Db {
    store: SlotStore,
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

/// A record that differs between two sets of records. `before` or `after` is `None` where that set
/// lacks the record.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedDiff {
    /// The collection the record is in.
    pub collection: String,
    /// The record's ID.
    pub id: String,
    /// The record as this copy holds it. `None` when this copy does not hold it.
    pub before: Option<Record>,
    /// The record as the other copy holds it. `None` when the other copy does not hold it.
    pub after: Option<Record>,
}

/// A `DecodedDiff` with each record in its text encoding, as a `Change` holds it. A merge returns
/// these too. There, `before` is the record before the merge and `after` is the record after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordDiff {
    /// The collection the record is in.
    pub collection: String,
    /// The record's ID.
    pub id: String,
    /// The record's text in this copy. `None` when this copy does not hold it.
    pub before: Option<String>,
    /// The record's text in the other copy. `None` when the other copy does not hold it.
    pub after: Option<String>,
}

impl From<RecordDiff> for Changed {
    fn from(diff: RecordDiff) -> Changed {
        Changed {
            collection: diff.collection,
            id: diff.id,
        }
    }
}

impl RecordDiff {
    /// `{ collection, id, before, after }`, leaving out a record that its store never held.
    pub fn to_json(&self) -> Json {
        let mut json = json!({ "collection": self.collection, "id": self.id });
        if let Some(before) = &self.before {
            json["before"] = before.as_str().into();
        }
        if let Some(after) = &self.after {
            json["after"] = after.as_str().into();
        }
        json
    }
}

/// Which copy a value comes from in a merge. `Ours` is the store merged into. `Theirs` is the
/// store merged from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// This copy.
    Ours,
    /// The other copy.
    Theirs,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Ours => "ours",
            Side::Theirs => "theirs",
        }
    }
}

/// An edit that a merge drops. An edit is a field that one side wrote since the base, the point
/// where the two copies last agreed.
#[derive(Clone, Debug, PartialEq)]
pub enum Conflict {
    /// Both sides set `field` since the base, to different values. `kept` names the side whose
    /// value the merge keeps. `base` is the field's value at the base, or `None` if the base lacks
    /// it.
    Field {
        /// The collection the record is in.
        collection: String,
        /// The record's ID.
        id: String,
        /// The field both copies set.
        field: String,
        /// The field's value in the base. `None` when the base has no such field.
        base: Option<Json>,
        /// The value this copy set.
        ours: Json,
        /// The value the other copy set.
        theirs: Json,
        /// The side whose value a merge keeps.
        kept: Side,
    },
    /// `deleted_by` deleted the record, and the other side edited the fields in `dropped`. A
    /// deletion wins, so the merge drops those edits.
    Deleted {
        /// The collection the record is in.
        collection: String,
        /// The record's ID.
        id: String,
        /// The side that deleted the record.
        deleted_by: Side,
        /// The fields the other side changed, which the deletion drops.
        dropped: BTreeMap<String, Json>,
    },
}

impl Conflict {
    /// `{ collection, id, field, base, ours, theirs, kept }` for a field, leaving out a `base`
    /// that is missing, or `{ collection, id, deletedBy, dropped, kept }` for a deleted record.
    /// `kept` is always the side that the merge keeps, `"ours"` or `"theirs"`.
    pub fn to_json(&self) -> Json {
        match self {
            Conflict::Field {
                collection,
                id,
                field,
                base,
                ours,
                theirs,
                kept,
            } => {
                let mut json =
                    json!({ "collection": collection, "id": id, "field": field, "ours": ours, "theirs": theirs, "kept": kept.name() });
                if let Some(base) = base {
                    json["base"] = base.clone();
                }
                json
            }
            Conflict::Deleted {
                collection,
                id,
                deleted_by,
                dropped,
            } => {
                json!({ "collection": collection, "id": id, "deletedBy": deleted_by.name(), "dropped": dropped, "kept": deleted_by.name() })
            }
        }
    }
}

/// Splits a stored key into its collection and ID. A key that does not split this way means the
/// file is damaged.
fn split_key(key: &str) -> Result<(&str, &str)> {
    records::parse_record_key(key).ok_or_else(|| Error::Damaged(format!("{key:?} is not a record key")))
}

/// Returns the fields that a side wrote since the base: the fields with a stamp that the base does
/// not hold.
fn edited<'a>(record: &'a Record, base: Option<&BTreeMap<String, records::Field>>) -> BTreeMap<&'a str, &'a Json> {
    let Record::Live(fields) = record else {
        return BTreeMap::new();
    };
    fields
        .iter()
        .filter(|(name, field)| base.and_then(|base| base.get(*name)).map(|was| &was.stamp) != Some(&field.stamp))
        .map(|(name, field)| (name.as_str(), &field.value))
        .collect()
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
        records::check_json_build()?;
        records::check_token(device, "device")?;
        Ok(Db {
            store: SlotStore::open_file(file)?,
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
        self.store.to_bytes()
    }

    /// Gives the size of the database file in bytes.
    pub fn size_bytes(&self) -> Result<u64> {
        self.store.size_bytes()
    }

    /// Gives the device name this copy stamps its writes with.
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
    /// For `api`, which keeps a transaction between a binding's calls.
    #[doc(hidden)]
    pub fn resume(&mut self, suspended: Suspended) -> Result<Tx<'_>> {
        Ok(Tx {
            tx: self.store.resume(suspended)?,
            device: &self.device,
        })
    }

    /// Merges in every record of `other` that differs from this store's, in one commit. It reads
    /// only the parts of the trees that differ, and leaves `other` unchanged. Returns the records
    /// changed here, in key order, each as it was before the merge and as it is after. A record is
    /// listed when anything stored for it changed, even if its values did not.
    pub fn merge_from(&mut self, other: &mut Db) -> Result<Vec<RecordDiff>> {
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
            changed.push(RecordDiff {
                collection: collection.into(),
                id: id.into(),
                before: difference.before.as_deref().map(str::to_owned),
                after: Some(record.into_owned()),
            });
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Lists every record that this store and `other` hold differently, in key order. `before` is
    /// this store's version and `after` is `other`'s. Like `merge_from`, it reads only the parts of
    /// the two trees that differ. It changes neither store.
    pub fn diff_decoded(&mut self, other: &mut Db) -> Result<Vec<DecodedDiff>> {
        self.store
            .diff_to(&mut other.store)?
            .into_iter()
            .map(|difference| {
                let (collection, id) = split_key(&difference.key)?;
                Ok(DecodedDiff {
                    collection: collection.into(),
                    id: id.into(),
                    before: difference.before.map(|text| records::decode(&text)).transpose()?,
                    after: difference.after.map(|text| records::decode(&text)).transpose()?,
                })
            })
            .collect()
    }

    /// `diff`, with each record left in its text encoding.
    pub fn diff(&mut self, other: &mut Db) -> Result<Vec<RecordDiff>> {
        self.store
            .diff_to(&mut other.store)?
            .into_iter()
            .map(|difference| {
                let (collection, id) = split_key(&difference.key)?;
                Ok(RecordDiff {
                    collection: collection.into(),
                    id: id.into(),
                    before: difference.before.map(|text| text.to_string()),
                    after: difference.after.map(|text| text.to_string()),
                })
            })
            .collect()
    }

    /// Lists the edits that merging `other` into this store would drop, in key order. `base` is
    /// where the two copies last agreed, such as the copy that a branch was made from. A field
    /// that both sides set to the same value is not a conflict. It changes none of the three stores.
    pub fn conflicts(&mut self, other: &mut Db, base: &mut Db) -> Result<Vec<Conflict>> {
        let mut found = Vec::new();
        for difference in self.store.diff_to(&mut other.store)? {
            let (Some(our_text), Some(their_text)) = (&difference.before, &difference.after) else {
                continue; // only one side holds the record, so neither side's edits are dropped
            };
            let base_text = base.store.begin().get(&difference.key)?;
            // A side that still holds the base's record has no edits to drop.
            if let Some(base_text) = &base_text
                && (**base_text == **our_text || **base_text == **their_text)
            {
                continue;
            }
            let base_fields = match base_text.map(|text| records::decode(&text)).transpose()? {
                Some(Record::Live(fields)) => Some(fields),
                // Deleted at the base, so deleted on both sides. There is nothing to drop.
                Some(Record::Deleted) => continue,
                None => None,
            };
            let (collection, id) = split_key(&difference.key)?;
            let (ours, theirs) = (records::decode(our_text)?, records::decode(their_text)?);
            let (our_edits, their_edits) = (edited(&ours, base_fields.as_ref()), edited(&theirs, base_fields.as_ref()));
            let deleted_by = match (&ours, &theirs) {
                (Record::Live(_), Record::Live(_)) => None,
                (Record::Deleted, Record::Live(_)) => Some(Side::Ours),
                (Record::Live(_), Record::Deleted) => Some(Side::Theirs),
                (Record::Deleted, Record::Deleted) => continue,
            };
            if let Some(deleted_by) = deleted_by {
                let dropped = match deleted_by {
                    Side::Ours => their_edits,
                    Side::Theirs => our_edits,
                };
                if !dropped.is_empty() {
                    found.push(Conflict::Deleted {
                        collection: collection.into(),
                        id: id.into(),
                        deleted_by,
                        dropped: dropped.into_iter().map(|(name, value)| (name.into(), value.clone())).collect(),
                    });
                }
                continue;
            }
            // The fields that both sides set, to different values.
            let mut both = our_edits
                .iter()
                .filter_map(|(name, ours)| Some((*name, *ours, *their_edits.get(name)?)))
                .filter(|(_, ours, theirs)| ours != theirs)
                .peekable();
            if both.peek().is_none() {
                continue;
            }
            // Ask the merge itself which side it keeps.
            let merged = merged(Some(our_text), their_text)?.map(|text| records::decode(&text)).transpose()?;
            let Record::Live(after) = merged.as_ref().unwrap_or(&ours) else {
                continue;
            };
            for (name, our_value, their_value) in both {
                let kept_ours = after.get(name).map(|field| &field.value) == Some(our_value);
                found.push(Conflict::Field {
                    collection: collection.into(),
                    id: id.into(),
                    field: name.into(),
                    base: base_fields.as_ref().and_then(|base| base.get(name)).map(|was| was.value.clone()),
                    ours: our_value.clone(),
                    theirs: their_value.clone(),
                    kept: if kept_ours { Side::Ours } else { Side::Theirs },
                });
            }
        }
        Ok(found)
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
        fetched: &HashMap<Hash, Arc<Node>>,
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

    /// Closes the database. A commit's last write is synced only by the next commit, or when the
    /// database is closed or dropped. Dropping a `Db` syncs too, but cannot say that the sync
    /// failed. So call `close` where you can act on the error.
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

/// A transaction on a `Db`, from `Db::begin`. Its reads see its own writes. Nothing reaches the
/// file until `commit`, and dropping it discards what it wrote.
#[must_use = "a transaction's writes are dropped unless it is committed"]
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

    /// Creates a record from a JSON object. Fails with `Error::Exists` for an ID that is in use,
    /// and with `Error::Deleted` for one that was deleted.
    pub fn insert(&mut self, collection: &str, id: &str, values: Json) -> Result<()> {
        let key = records::record_key(collection, id)?;
        match self.tx.get(&key)? {
            Some(text) if records::is_deleted(&text) => {
                return Err(Error::Deleted(format!("{key} was deleted; a deleted ID is never used again")));
            }
            Some(_) => return Err(Error::Exists(format!("{key} already exists"))),
            None => {}
        }
        self.write(&key, records::LIVE, values)
    }

    /// Sets the fields of a JSON object on a live record, leaving its other fields alone. Fails
    /// with `Error::NotFound` for a record that this store has never held, and with
    /// `Error::Deleted` for one that was deleted.
    pub fn update(&mut self, collection: &str, id: &str, patch: Json) -> Result<()> {
        let key = records::record_key(collection, id)?;
        let text = match self.tx.get(&key)? {
            Some(text) if records::is_deleted(&text) => return Err(Error::Deleted(format!("{key} was deleted"))),
            Some(text) => text,
            None => return Err(Error::NotFound(format!("{key} does not exist"))),
        };
        self.write(&key, &text, patch)
    }

    /// Deletes a live record and retires its ID. Deleting a deleted record changes nothing, so a
    /// delete is safe to repeat. Fails with `Error::NotFound` for a record that this store has
    /// never held, so that a mistyped ID does not retire an ID by accident.
    pub fn delete(&mut self, collection: &str, id: &str) -> Result<()> {
        let key = records::record_key(collection, id)?;
        match self.tx.get(&key)? {
            Some(text) if records::is_deleted(&text) => Ok(()),
            Some(_) => self.tx.put(&key, records::DELETED),
            None => Err(Error::NotFound(format!("{key} does not exist"))),
        }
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

    /// Says whether a record is live, deleted, or was never here.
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

    /// How many of the collection's records are deleted.
    pub fn deleted_count(&mut self, collection: &str) -> Result<usize> {
        let mut scan = self.scan(collection)?;
        let mut count = 0;
        while let Some((_, text)) = self.tx.next(&mut scan.cursor)? {
            count += usize::from(records::is_deleted(&text));
        }
        Ok(count)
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
    /// the writes. For `api`, which keeps a transaction between a binding's calls.
    #[doc(hidden)]
    pub fn suspend(self) -> Suspended {
        self.tx.suspend()
    }

    /// Commits the transaction. Writes nothing if the transaction changed nothing.
    pub fn commit(self) -> Result<()> {
        self.tx.commit()
    }
}
