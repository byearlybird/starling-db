//! The API that every language's binding exposes. JavaScript's is wasm.rs. Swift's, Kotlin's and
//! any other would sit on this module in the same way.
//!
//! A binding differs from a Rust program in three ways, and this module handles each one once:
//! - Values cross as JSON. So every call here takes and returns `serde_json` values, in the shapes
//!   that packages/core/src/wasm.d.ts describes. A binding only converts them to its own language.
//! - The other language cannot hold a Rust borrow between calls. So a `Database` is a handle that
//!   can be shared, and a transaction is set aside between the calls on its `Transaction`.
//! - The other language may call from any thread. So a `Database` locks itself for each call. On
//!   every target but the browser's, it is `Send` and `Sync`.
//!
//! Errors are `crate::Error`. `Error::code` names the kind of each, the same in every language.
//!
//! A Rust program has no such limits, and uses `Db` directly.
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::ThreadId;

use serde_json::{Value as Json, json};

use crate::db::{Change, Changed, Conflict, Db, RecordDiff, State, Tx};
use crate::hash::hex;
use crate::query::{Filter, Query, Scalar};
use crate::records::{self, Field, Record, Stamp};
use crate::slots::Suspended;
use crate::sync::{ROUNDS, SyncReply, SyncRequest, SyncSession, SyncStep};
use crate::{Error, Result};

struct Inner {
    /// `None` once the database is closed.
    db: Option<Db>,
    /// The transaction that a `transaction` function is running in.
    open: Option<Open>,
    /// How many transactions `transaction` has begun. The number tells one transaction's
    /// `Transaction` from an earlier one's.
    begun: u32,
}

/// The transaction that a `transaction` function is running in.
struct Open {
    /// Its number, which tells its `Transaction` from an earlier transaction's.
    number: u32,
    /// The thread that runs its function. A call from that thread on the `Database` itself can
    /// never be answered, so it is refused. A call from any other thread waits.
    thread: ThreadId,
    /// The transaction itself, set aside between the calls on its `Transaction`.
    suspended: Suspended,
}

/// A database and what tells a waiting thread that its transaction has ended.
struct Shared {
    inner: Mutex<Inner>,
    ended: Condvar,
}

impl Shared {
    /// Locks the database for a call on the `Database` itself. If another thread is running a
    /// transaction, this waits until it ends, as it would wait for any other call of that thread.
    /// If this thread is running one, the lock is given at once, and `Inner::db` refuses the call.
    fn lock_between_transactions(&self) -> Result<MutexGuard<'_, Inner>> {
        let mut inner = lock(&self.inner)?;
        while inner.open.as_ref().is_some_and(|open| open.thread != std::thread::current().id()) {
            inner = self.ended.wait(inner).map_err(|_| poisoned())?;
        }
        Ok(inner)
    }
}

impl Inner {
    /// The database, for a call made on `Database` itself. It is refused inside a `transaction`
    /// function. A second transaction would not see the first one's writes, and could not commit
    /// beside it. The caller has already waited out a transaction of another thread.
    fn db(&mut self) -> Result<&mut Db> {
        if self.open.is_some() {
            return invalid("a transaction is running: inside its function, use the `tx` it is given");
        }
        self.db.as_mut().ok_or_else(closed)
    }
}

fn invalid<T>(message: &str) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

fn closed() -> Error {
    Error::Invalid("the database is closed".into())
}

fn lock(inner: &Mutex<Inner>) -> Result<MutexGuard<'_, Inner>> {
    inner.lock().map_err(|_| poisoned())
}

/// A call that panicked may have stopped halfway, so what it left cannot be trusted.
fn poisoned() -> Error {
    Error::Unusable("an earlier call on this database panicked: open the database again".into())
}

/// What both a `Database` and a transaction's `Transaction` can do. On a `Database`, each write is
/// a commit of its own.
pub trait Operations {
    /// Runs `run` on a transaction and keeps what it wrote.
    #[doc(hidden)]
    fn writing<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T>;

    /// Runs `run` on a transaction that it only reads.
    #[doc(hidden)]
    fn reading<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T>;

    /// Creates a record from a JSON object. Fails with the code "exists" if a live record has the
    /// ID, and "deleted" if a deleted one has it.
    fn insert(&self, collection: &str, id: &str, values: &Json) -> Result<()> {
        self.writing(|tx| tx.insert(collection, id, values.clone()))
    }

    /// Sets some fields of a live record, and leaves the others alone. Fails with the code
    /// "not-found" if no record has ever had the ID, and "deleted" if the record is deleted.
    fn update(&self, collection: &str, id: &str, values: &Json) -> Result<()> {
        self.writing(|tx| tx.update(collection, id, values.clone()))
    }

    /// Deletes a record and retires its ID. Deleting a deleted record does nothing. Fails with the
    /// code "not-found" if no record has ever had the ID.
    fn delete(&self, collection: &str, id: &str) -> Result<()> {
        self.writing(|tx| tx.delete(collection, id))
    }

    /// The record's values, or `None` if it is missing or deleted.
    fn get(&self, collection: &str, id: &str) -> Result<Option<Json>> {
        self.reading(|tx| Ok(tx.get(collection, id)?.map(Json::Object)))
    }

    /// `{ kind: "live", values }`, `{ kind: "deleted" }` or `{ kind: "absent" }`.
    fn state(&self, collection: &str, id: &str) -> Result<Json> {
        self.reading(|tx| {
            Ok(match tx.state(collection, id)? {
                State::Live(values) => json!({ "kind": "live", "values": values }),
                State::Deleted => json!({ "kind": "deleted" }),
                State::Absent => json!({ "kind": "absent" }),
            })
        })
    }

    /// The matching live records as `[{ id, values }]`. `options` is
    /// `{ where, orderBy, offset, limit }`, each optional. Without `options`, it gives every
    /// record in ID order.
    fn query(&self, collection: &str, options: Option<&Json>) -> Result<Json> {
        self.reading(|tx| {
            let found = tx.query(collection, &query_options(options)?)?;
            let found = found.into_iter().map(|record| json!({ "id": record.id, "values": record.values }));
            Ok(Json::Array(found.collect()))
        })
    }

    /// How many records `query` would give for the same `options` without their offset and limit.
    fn count(&self, collection: &str, options: Option<&Json>) -> Result<usize> {
        self.reading(|tx| tx.count(collection, &query_options(options)?))
    }

    /// How many matching records hold each value of `field`. The key `None` counts the records
    /// without a single value there. `options` is `{ where }`, or left out. JSON has no map with
    /// such keys, so each binding gives this in its own language's map.
    fn count_by(&self, collection: &str, field: &str, options: Option<&Json>) -> Result<BTreeMap<Option<Scalar>, usize>> {
        self.reading(|tx| {
            let filter = options.map(count_by_filter).transpose()?.flatten();
            tx.count_by(collection, field, filter.as_ref())
        })
    }

    /// The names of the collections that anything was ever written to, in order.
    fn collections(&self) -> Result<Vec<String>> {
        self.reading(|tx| tx.collections())
    }

    /// `{ [field]: { counter, device } }`: the stamp that each field of a live record was last
    /// written at. `None` if the record is missing or deleted.
    fn stamps(&self, collection: &str, id: &str) -> Result<Option<Json>> {
        self.reading(|tx| {
            let Some(stamps) = tx.stamps(collection, id)? else {
                return Ok(None);
            };
            let stamps = stamps
                .into_iter()
                .map(|(name, stamp)| (name, json!({ "counter": stamp.counter, "device": stamp.device })));
            Ok(Some(Json::Object(stamps.collect())))
        })
    }

    /// The IDs of the collection's deleted records, in order, up to `limit` of them.
    fn deleted_ids(&self, collection: &str, limit: Option<usize>) -> Result<Vec<String>> {
        self.reading(|tx| tx.deleted_ids(collection, limit))
    }

    /// How many of the collection's records are deleted.
    fn deleted_count(&self, collection: &str) -> Result<usize> {
        self.reading(|tx| tx.deleted_count(collection))
    }
}

fn query_options(options: Option<&Json>) -> Result<Query> {
    options.map_or_else(|| Ok(Query::default()), Query::parse)
}

/// Reads `{ where }`, the only option that `count_by` takes.
fn count_by_filter(options: &Json) -> Result<Option<Filter>> {
    let Json::Object(options) = options else {
        return invalid("countBy options must be an object");
    };
    if let Some(name) = options.keys().find(|name| *name != "where") {
        return Err(Error::Invalid(format!("unknown countBy option {name:?}")));
    }
    options.get("where").map(Filter::parse).transpose()
}

fn changed_json(changed: &[Changed]) -> Json {
    let changed = changed
        .iter()
        .map(|record| json!({ "collection": record.collection, "id": record.id }));
    Json::Array(changed.collect())
}

/// A database, as a handle that a binding can share and call from any thread. Each call locks the
/// database until it returns. Cloning the handle gives another handle to the same database.
///
/// A transaction counts as one call. While one thread runs a `transaction` function, a call from
/// another thread waits until that function returns and its writes are committed.
#[derive(Clone)]
pub struct Database {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Database").finish_non_exhaustive()
    }
}

impl Database {
    /// Wraps a database that is already open.
    pub fn new(db: Db) -> Database {
        let inner = Inner {
            db: Some(db),
            open: None,
            begun: 0,
        };
        let shared = Shared {
            inner: Mutex::new(inner),
            ended: Condvar::new(),
        };
        Database { shared: Arc::new(shared) }
    }

    /// Opens the database in the file at `path`, and creates the file if there is none. See
    /// `Db::open_file` for `device`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: impl AsRef<std::path::Path>, device: &str) -> Result<Database> {
        Db::open(path, device).map(Database::new)
    }

    /// Opens an empty database in memory. See `Db::open_file` for `device`.
    pub fn in_memory(device: &str) -> Result<Database> {
        Db::in_memory(device).map(Database::new)
    }

    /// Opens a database in memory from the bytes of a database's file, as `to_bytes` gives them.
    pub fn from_bytes(bytes: Vec<u8>, device: &str) -> Result<Database> {
        Db::from_bytes(bytes, device).map(Database::new)
    }

    fn with<T>(&self, run: impl FnOnce(&mut Db) -> Result<T>) -> Result<T> {
        run(self.shared.lock_between_transactions()?.db()?)
    }

    /// Locks this database and `others` for one call, and runs `run` on all of them, this one
    /// first. Returns `None` if any two are the same database, which has only one lock. The locks
    /// are always taken in the same order, so two threads that name the same databases the other
    /// way round cannot each wait for the other.
    fn with_others<T>(&self, others: &[&Database], run: impl FnOnce(&mut [&mut Db]) -> Result<T>) -> Result<Option<T>> {
        // Each database with its place in the order they were named in.
        let mut all: Vec<(usize, &Arc<Shared>)> = std::iter::once(self)
            .chain(others.iter().copied())
            .map(|db| &db.shared)
            .enumerate()
            .collect();
        all.sort_by_key(|(_, shared)| Arc::as_ptr(shared));
        if all.windows(2).any(|pair| Arc::ptr_eq(pair[0].1, pair[1].1)) {
            return Ok(None);
        }
        let this_thread = std::thread::current().id();
        let mut guards = loop {
            let mut guards = Vec::with_capacity(all.len());
            let mut busy = None;
            for (place, shared) in &all {
                let guard = lock(&shared.inner)?;
                if guard.open.as_ref().is_some_and(|open| open.thread != this_thread) {
                    busy = Some((*shared, guard));
                    break;
                }
                guards.push((*place, guard));
            }
            let Some((shared, guard)) = busy else { break guards };
            // Another thread is running a transaction on one of them. Wait for it with no other
            // database locked, so that its function can use those, then lock them all again.
            drop(guards);
            drop(shared.ended.wait(guard).map_err(|_| poisoned())?);
        };
        guards.sort_by_key(|(place, _)| *place);
        let mut dbs = guards.iter_mut().map(|(_, guard)| guard.db()).collect::<Result<Vec<_>>>()?;
        run(&mut dbs).map(Some)
    }

    /// The root hash, as 32 hex characters. Two databases have equal roots exactly when they hold
    /// the same records. `None` when the database is empty.
    pub fn root(&self) -> Result<Option<String>> {
        // Read even while a transaction runs. The root is that of the last commit.
        let inner = lock(&self.shared.inner)?;
        Ok(inner.db.as_ref().ok_or_else(closed)?.root().map(|root| hex(&root)))
    }

    /// Calls `run` with a `tx` to read and write through. Then it commits everything `run` wrote
    /// as one commit, and returns what `run` returned. Reads on `tx` see its earlier writes. If
    /// `run` fails, nothing is written and its error is returned. Transactions do not nest.
    ///
    /// The database is not locked while `run` runs, so `run` may call into another language.
    /// Inside `run`, a call on the `Database` itself is refused: use `tx`. A call from another
    /// thread waits until `run` has returned and its writes are committed.
    pub fn transaction<T, E: From<Error>>(&self, run: impl FnOnce(&Transaction) -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        let number = {
            let mut inner = self.shared.lock_between_transactions()?;
            if inner.open.is_some() {
                return Err(Error::Invalid("a transaction is already running; they do not nest".into()).into());
            }
            let suspended = inner.db()?.begin().suspend();
            inner.begun += 1;
            inner.open = Some(Open {
                number: inner.begun,
                thread: std::thread::current().id(),
                suspended,
            });
            inner.begun
        };
        let tx = Transaction {
            shared: Arc::downgrade(&self.shared),
            number,
        };
        // Ends the transaction however `run` ends, a panic included. Otherwise the database would
        // refuse or keep waiting every later call.
        let ending = Ending(&self.shared);
        let returned = run(&tx)?; // On an error, `ending` drops the transaction with its writes.
        // The transaction stays open until its commit is done. So a thread that waits for it
        // cannot write between the two.
        let mut inner = lock(&self.shared.inner)?;
        let open = inner
            .open
            .take()
            .ok_or_else(|| Error::Unusable("the transaction could not go on after a call on it failed: open the database again".into()))?;
        let db = inner.db.as_mut().ok_or_else(closed)?;
        db.resume(open.suspended).and_then(Tx::commit)?;
        drop(inner);
        drop(ending);
        Ok(returned)
    }

    /// Makes many writes in one commit, all or none. `writes` is an array of
    /// `{ op: "insert" | "update", collection, id, values }` and `{ op: "delete", collection, id }`.
    pub fn write(&self, writes: &Json) -> Result<()> {
        let Json::Array(writes) = writes else {
            return invalid("writes must be an array");
        };
        self.writing(|tx| writes.iter().try_for_each(|write| tx.apply(write)))
    }

    /// Merges in every record of `other` that differs from this database's. Returns the records it
    /// changed here as `[{ collection, id, before, after }]`. `before` and `after` are the record
    /// before and after the merge, each in its text encoding. `before` is left out if this
    /// database did not hold the record.
    pub fn merge_from(&self, other: &Database) -> Result<Json> {
        let merged = self.with_others(&[other], |dbs| {
            let [ours, theirs] = dbs else {
                unreachable!("two databases were named")
            };
            ours.merge_from(theirs)
        })?;
        // A database holds nothing that differs from itself.
        Ok(merged.unwrap_or_default().iter().map(RecordDiff::to_json).collect())
    }

    /// Lists every record that this database and `other` hold differently, in key order, as
    /// `[{ collection, id, before, after }]`. `before` is this database's record and `after` is
    /// the other's, each in its text encoding, or left out if that database has never held the
    /// record. It reads only the parts of the two files that differ, and changes neither.
    pub fn diff(&self, other: &Database) -> Result<Json> {
        let differences = self.with_others(&[other], |dbs| {
            let [ours, theirs] = dbs else {
                unreachable!("two databases were named")
            };
            ours.diff(theirs)
        })?;
        Ok(differences.unwrap_or_default().iter().map(RecordDiff::to_json).collect())
    }

    /// Lists the edits that merging `other` into this database would drop, judged against `base`,
    /// where the two last agreed. Each is `{ collection, id, field, base, ours, theirs, kept }` for
    /// a field that both sides set, or `{ collection, id, deletedBy, dropped, kept }` for a record
    /// that one side deleted and the other edited. It changes none of the three databases.
    pub fn conflicts(&self, other: &Database, base: &Database) -> Result<Json> {
        let conflicts = self.with_others(&[other, base], |dbs| {
            let [ours, theirs, base] = dbs else {
                unreachable!("three databases were named")
            };
            ours.conflicts(theirs, base)
        })?;
        let Some(conflicts) = conflicts else {
            return invalid("conflicts needs three different databases");
        };
        Ok(conflicts.iter().map(Conflict::to_json).collect())
    }

    /// The database's whole file, to save elsewhere or to open with `from_bytes`.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.with(|db| db.to_bytes())
    }

    /// How large the database's file is.
    pub fn size_bytes(&self) -> Result<u64> {
        self.with(|db| db.size_bytes())
    }

    /// Reads everything in the file and checks it against its hashes. Fails where the file is
    /// damaged.
    pub fn verify(&self) -> Result<()> {
        self.with(|db| db.verify())
    }

    /// One record as `merge` takes it, `{ collection, id, record }`, or `None` if this database
    /// has never held it.
    pub fn change(&self, collection: &str, id: &str) -> Result<Option<Json>> {
        self.with(|db| Ok(db.change(collection, id)?.map(|change| change.to_json())))
    }

    /// Every record as `merge` takes it, in key order. It reads the whole file.
    pub fn changes(&self) -> Result<Json> {
        self.with(|db| Ok(db.changes()?.iter().map(Change::to_json).collect()))
    }

    /// Merges changes from another database in one commit. Changes may come in any order, any
    /// number of times. A change is `{ collection, id, record }`, with the record in its text
    /// encoding. Returns the records it changed here as `[{ collection, id }]`.
    pub fn merge(&self, changes: &Json) -> Result<Json> {
        let Json::Array(changes) = changes else {
            return invalid("changes must be an array");
        };
        let changes = changes.iter().map(Change::from_json).collect::<Result<Vec<_>>>()?;
        self.with(|db| Ok(changed_json(&db.merge(&changes)?)))
    }

    /// Answers a sync request from another copy. It merges in the records the request brings, then
    /// answers with what the request asks for. The answer is
    /// `{ root, nodes, changes, want, after, gone }`. Each part except the root is left out when
    /// empty.
    pub fn answer_sync(&self, request: &Json) -> Result<Json> {
        let request = SyncRequest::from_json(request)?;
        self.with(|db| Ok(db.answer_sync(&request)?.to_json()))
    }

    /// Starts a sync with another copy. Send `session.request().to_json()` there, and finish with
    /// its answer.
    pub fn ask_sync(&self) -> Result<SyncSession> {
        self.with(|db| db.ask_sync())
    }

    /// Merges in `reply`, the answer to the session's request, and returns `{ changed, next }`.
    /// `changed` is the records it changed here. `next` is the next request to send and finish
    /// the same way, or "same" or "differ".
    pub fn finish_sync(&self, session: &mut SyncSession, reply: &Json) -> Result<Json> {
        let reply = SyncReply::from_json(reply)?;
        let (changed, step) = self.with(|db| db.finish_sync(session, &reply))?;
        let next = match step {
            SyncStep::Send => session.request().to_json(),
            SyncStep::Same => "same".into(),
            SyncStep::Differ => "differ".into(),
        };
        Ok(json!({ "changed": changed_json(&changed), "next": next }))
    }

    /// Syncs with the copy that `exchange` reaches. `exchange` takes each request to that copy and
    /// brings back its `answer_sync`. Returns `{ changed, same }`: the records the answers changed
    /// here, and whether the two copies ended with the same records. They do unless one of them
    /// was written to while they synced.
    ///
    /// The database is not locked while `exchange` runs, so it can be read and written meanwhile.
    /// `exchange` blocks. A binding whose requests are asynchronous takes the same steps itself,
    /// with `ask_sync` and `finish_sync`.
    pub fn sync<E: From<Error>>(&self, mut exchange: impl FnMut(&Json) -> std::result::Result<Json, E>) -> std::result::Result<Json, E> {
        let mut all = BTreeMap::new();
        let mut same = false;
        for _ in 0..ROUNDS {
            let mut session = self.ask_sync()?;
            let mut request = session.request().to_json();
            let next = loop {
                let reply = exchange(&request)?;
                let mut finished = self.finish_sync(&mut session, &reply)?;
                if let Json::Array(changed) = finished["changed"].take() {
                    all.extend(changed.into_iter().map(|record| (record.to_string(), record)));
                }
                match finished["next"].take() {
                    Json::String(next) => break next,
                    next => request = next,
                }
            };
            same = next == "same";
            if same {
                break;
            }
        }
        Ok(json!({ "changed": all.into_values().collect::<Vec<_>>(), "same": same }))
    }

    /// Flushes and releases the file, so that it can be opened again. Every later call on this
    /// database, from any handle to it, fails. Closing a closed database does nothing.
    pub fn close(&self) -> Result<()> {
        let mut inner = self.shared.lock_between_transactions()?;
        if inner.open.is_some() {
            return invalid("a transaction is running: close the database after its function returns");
        }
        inner.db.take().map_or(Ok(()), Db::close)
    }
}

impl Operations for Database {
    fn writing<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        self.with(|db| {
            let mut tx = db.begin();
            let result = run(&mut tx)?;
            tx.commit()?;
            Ok(result)
        })
    }

    fn reading<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        self.with(|db| run(&mut db.begin()))
    }
}

/// Ends the open transaction when `transaction` is done with it, and wakes the threads that wait
/// for it. Whatever the transaction wrote and did not commit is dropped.
struct Ending<'d>(&'d Shared);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.0.inner.lock() {
            inner.open = None;
        }
        self.0.ended.notify_all();
    }
}

/// What a `transaction` function is given. It works only until that function returns. Its reads
/// see its own writes.
#[derive(Clone)]
pub struct Transaction {
    /// Weak, so a `Transaction` that the other language still holds does not keep a closed
    /// database's file open.
    shared: Weak<Shared>,
    number: u32,
}

impl Transaction {
    /// Resumes the open transaction for `run`, then suspends it again with what `run` wrote.
    fn within<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        let ended = "this transaction has ended: a `tx` works only until its function returns";
        let Some(shared) = self.shared.upgrade() else {
            return invalid(ended);
        };
        let mut inner = lock(&shared.inner)?;
        let inner = &mut *inner;
        let open = match inner.open.take() {
            Some(open) if open.number == self.number => open,
            other => {
                inner.open = other; // another transaction's, which is left as it was
                return invalid(ended);
            }
        };
        // If the transaction cannot be resumed, it is left ended, and its function's commit fails.
        let mut tx = inner.db.as_mut().ok_or_else(closed)?.resume(open.suspended)?;
        let result = run(&mut tx);
        // A write that was refused changed nothing, so the transaction goes on either way.
        inner.open = Some(Open {
            suspended: tx.suspend(),
            ..open
        });
        result
    }
}

impl Operations for Transaction {
    fn writing<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        self.within(run)
    }

    fn reading<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        self.within(run)
    }
}

/// The fields of a record in its text encoding, as `[{ name, stamp, json }]`. The stamp is
/// `<counter>.<device>`, and the value is its JSON text. `None` for a deleted record.
pub fn record_fields(record: &str) -> Result<Option<Json>> {
    let fields = match records::decode(record)? {
        Record::Deleted => return Ok(None),
        Record::Live(fields) => fields,
    };
    let fields = fields
        .iter()
        .map(|(name, field)| json!({ "name": name, "stamp": field.stamp.to_string(), "json": field.value.to_string() }));
    Ok(Some(Json::Array(fields.collect())))
}

/// How a record differs between two versions, each in its text encoding or left out if there is
/// none, as `{ before, after, fields }`. `before` and `after` are `"live"`, `"deleted"` or
/// `"absent"`. `fields` maps each field whose value differs to `{ before, after }`.
pub fn record_diff(before: Option<&str>, after: Option<&str>) -> Result<Json> {
    Ok(records::compare(before, after)?.to_json())
}

/// The text encoding of a live record with these fields, each as `record_fields` gives them.
pub fn record_text(fields: &Json) -> Result<String> {
    let Json::Array(fields) = fields else {
        return invalid("a record's fields must be an array");
    };
    let mut record = BTreeMap::new();
    for field in fields {
        let (Some(name), Some(stamp), Some(json)) = (field["name"].as_str(), field["stamp"].as_str(), field["json"].as_str()) else {
            return invalid("a record's field needs a string `name`, `stamp` and `json`");
        };
        let Some(stamp) = Stamp::parse(stamp) else {
            return invalid("a field's stamp must be <counter>.<device>");
        };
        let Ok(value) = serde_json::from_str(json) else {
            return invalid("a field's json must be JSON text");
        };
        record.insert(name.to_owned(), Field { stamp, value });
    }
    let text = records::encode(&Record::Live(record));
    // Refuses a field name or device that no store would write. The fault is in what the caller
    // gave, not in any file.
    records::check(&text).map_err(|error| Error::Invalid(error.to_string()))?;
    Ok(text)
}

/// Fails to compile if a `Database` could not be shared between threads.
#[cfg(not(target_arch = "wasm32"))]
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<Database>();
    shared::<SyncSession>();
};
