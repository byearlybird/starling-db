// Collections of records in a slot store: local writes, queries, and merging with another store.
//
// Every write, local or merged in, goes through the merge rule in records.rs. The tree stores
// nothing about this device. So two stores that have merged each other's records hold the same
// tree and the same root hash, whatever order the writes and merges happened in.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use serde_json::Value as Json;

use crate::file::File;
use crate::hash::Hash;
use crate::mst::{self, Node, Pointer};
use crate::query::{self, Direction, Filter, Query, Scalar};
use crate::records::{self, Field, Record, Stamp, Values};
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

/// A record as another store needs it to merge: whole, with every field's stamp.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub collection: String,
    pub id: String,
    pub record: Record,
}

/// A record a merge changed in this store.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Changed {
    pub collection: String,
    pub id: String,
}

/// `theirs` merged into `ours`, or `None` if this store already holds all of it.
fn merged(ours: Option<Record>, theirs: Record) -> Option<Record> {
    let Some(ours) = ours else { return Some(theirs) };
    let merged = records::merge(ours.clone(), theirs);
    (merged != ours).then_some(merged)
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
    /// copy in the stamps of its writes. It must differ from every other copy's and stay the same
    /// across opens, or two different writes could carry the same stamp.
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
            let Some((collection, id)) = records::parse_record_key(&difference.key) else {
                return Err(Error::Damaged(format!("{:?} is not a record key", difference.key)));
            };
            let ours = difference.before.map(|ours| records::parse(&ours)).transpose()?;
            let Some(merged) = merged(ours, records::decode(&theirs)?) else {
                continue;
            };
            tx.put(&difference.key, &records::encode(&merged))?;
            changed.push(Changed {
                collection: collection.into(),
                id: id.into(),
            });
        }
        tx.commit()?;
        Ok(changed)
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
            records::check(record)?;
            let Some(merged) = merged(read_record(&mut tx, &key)?, record.clone()) else {
                continue;
            };
            tx.put(&key, &records::encode(&merged))?;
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
    let Some((collection, id)) = records::parse_record_key(key) else {
        return Err(Error::Damaged(format!("{key:?} is not a record key")));
    };
    Ok(Change {
        collection: collection.into(),
        id: id.into(),
        record: records::parse(text)?,
    })
}

fn read_record(tx: &mut Transaction, key: &str) -> Result<Option<Record>> {
    tx.get(key)?.map(|text| records::parse(&text)).transpose()
}

pub struct Tx<'d> {
    tx: Transaction<'d>,
    device: &'d str,
}

impl Tx<'_> {
    /// Creates a record from a JSON object. An ID already in use, or deleted, is refused.
    pub fn insert(&mut self, collection: &str, id: &str, values: Json) -> Result<()> {
        let key = records::record_key(collection, id)?;
        match read_record(&mut self.tx, &key)? {
            Some(Record::Live(_)) => return Err(Error::Invalid(format!("{key} already exists"))),
            Some(Record::Deleted) => return Err(Error::Invalid(format!("{key} was deleted; a deleted ID is never used again"))),
            None => {}
        }
        let fields = self.stamped(values, 1)?;
        self.tx.put(&key, &records::encode(&Record::Live(fields)))
    }

    /// Sets the fields of a JSON object on a live record, leaving its other fields alone. When two
    /// stores update different fields of one record, merging keeps both.
    pub fn update(&mut self, collection: &str, id: &str, patch: Json) -> Result<()> {
        let key = records::record_key(collection, id)?;
        let mut fields = match read_record(&mut self.tx, &key)? {
            Some(Record::Live(fields)) => fields,
            Some(Record::Deleted) => return Err(Error::Invalid(format!("{key} was deleted"))),
            None => return Err(Error::Invalid(format!("{key} does not exist"))),
        };
        // Above every stamp in the record, so this write wins over all this store has seen of it.
        // Refused at the last counter: one that wrapped around would lose to every write before it.
        let counter = records::max_counter(&fields)
            .checked_add(1)
            .ok_or_else(|| Error::Invalid(format!("{key} holds the last counter there is, so it can't be updated")))?;
        fields.extend(self.stamped(patch, counter)?);
        self.tx.put(&key, &records::encode(&Record::Live(fields)))
    }

    /// Deletes the record and retires its ID, whether or not this store holds the record yet.
    pub fn delete(&mut self, collection: &str, id: &str) -> Result<()> {
        let key = records::record_key(collection, id)?;
        self.tx.put(&key, &records::encode(&Record::Deleted))
    }

    fn stamped(&self, values: Json, counter: u64) -> Result<BTreeMap<String, Field>> {
        let Json::Object(values) = values else {
            return Err(Error::Invalid(format!("a record's values must be a JSON object, not {values}")));
        };
        let stamp = Stamp {
            counter,
            device: self.device.into(),
        };
        values
            .into_iter()
            .map(|(name, value)| {
                records::check_token(&name, "field name")?;
                Ok((
                    name,
                    Field {
                        stamp: stamp.clone(),
                        value,
                    },
                ))
            })
            .collect()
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
        Ok(match read_record(&mut self.tx, &records::record_key(collection, id)?)? {
            Some(Record::Live(fields)) => Some(fields.into_iter().map(|(name, field)| (name, field.stamp)).collect()),
            Some(Record::Deleted) | None => None,
        })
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
