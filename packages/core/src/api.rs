//! The API that a binding to another language exposes. The only binding is JavaScript's, wasm.rs.
//!
//! A binding differs from a Rust program in two ways, and this module handles each one once:
//! - Values cross as JSON. So every call here takes and returns `serde_json` values, in the shapes
//!   that packages/core/src/wasm.d.ts describes. A binding only converts them to its own language.
//!   `get` and `query` return records as JSON text instead, copied from the stored records without
//!   parsing them. A binding parses that text once, in its own language.
//! - The other language cannot hold a Rust borrow between calls. So a `Database` is a handle that
//!   can be shared, and a transaction is set aside between the calls on its `Transaction`.
//!
//! Errors are `crate::Error`. `Error::code` names the kind of each, the same in every language.
//!
//! A Rust program has no such limits, and uses `Db` directly.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use serde_json::{Value as Json, json};

use crate::db::{Db, State, Tx};
use crate::hash::hex;
use crate::query::{Filter, Query, Scalar};
use crate::slots::Suspended;
use crate::sync::{SyncReply, SyncRequest, SyncStep, Syncer};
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
    /// The transaction itself, set aside between the calls on its `Transaction`.
    suspended: Suspended,
}

impl Inner {
    /// The database, for a call made on `Database` itself. It is refused inside a `transaction`
    /// function. A second transaction would not see the first one's writes, and could not commit
    /// beside it.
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
    Error::Closed("the database is closed".into())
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

    /// The JSON text of the record's values, an object. `None` if it is missing or deleted.
    fn get(&self, collection: &str, id: &str) -> Result<Option<String>> {
        self.reading(|tx| tx.get_json(collection, id))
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

    /// The JSON text of the matching live records, `[{ id, values }]`. `options` is
    /// `{ where, orderBy, offset, limit }`, each optional. Without `options`, it gives every
    /// record in ID order.
    fn query(&self, collection: &str, options: Option<&Json>) -> Result<String> {
        self.reading(|tx| tx.query_json(collection, &query_options(options)?))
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

/// A database, as a handle that a binding can share. Cloning the handle gives another handle to the
/// same database. It belongs to the thread that opened it.
#[derive(Clone)]
pub struct Database {
    inner: Rc<RefCell<Inner>>,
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
        Database {
            inner: Rc::new(RefCell::new(inner)),
        }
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
        run(self.inner.borrow_mut().db()?)
    }

    /// The root hash, as 32 hex characters. Two databases have equal roots exactly when they hold
    /// the same records. `None` when the database is empty.
    pub fn root(&self) -> Result<Option<String>> {
        // Read even while a transaction runs. The root is that of the last commit.
        let inner = self.inner.borrow();
        Ok(inner.db.as_ref().ok_or_else(closed)?.root().map(|root| hex(&root)))
    }

    /// Calls `run` with a `tx` to read and write through. Then it commits everything `run` wrote
    /// as one commit, and returns what `run` returned. Reads on `tx` see its earlier writes. If
    /// `run` fails, nothing is written and its error is returned. Transactions do not nest.
    ///
    /// Inside `run`, a call on the `Database` itself is refused: use `tx`.
    pub fn transaction<T, E: From<Error>>(&self, run: impl FnOnce(&Transaction) -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        let number = {
            let mut inner = self.inner.borrow_mut();
            if inner.open.is_some() {
                return Err(Error::Invalid("a transaction is already running; they do not nest".into()).into());
            }
            let suspended = inner.db()?.begin().suspend();
            inner.begun += 1;
            inner.open = Some(Open {
                number: inner.begun,
                suspended,
            });
            inner.begun
        };
        let tx = Transaction {
            inner: Rc::downgrade(&self.inner),
            number,
        };
        // Ends the transaction however `run` ends, a panic included. Otherwise the database would
        // refuse every later call.
        let _ending = Ending(&self.inner);
        let returned = run(&tx)?; // On an error, `_ending` drops the transaction with its writes.
        let mut inner = self.inner.borrow_mut();
        let open = inner
            .open
            .take()
            .ok_or_else(|| Error::Unusable("the transaction could not go on after a call on it failed: open the database again".into()))?;
        let db = inner.db.as_mut().ok_or_else(closed)?;
        db.resume(open.suspended).and_then(Tx::commit)?;
        Ok(returned)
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

    /// Answers a sync request from another copy. It merges in the records the request brings, then
    /// answers with what the request asks for. The answer is
    /// `{ root, nodes, changes, want, gone }`. Each part except the root is left out when
    /// empty.
    pub fn answer_sync(&self, request: &Json) -> Result<Json> {
        let request = SyncRequest::from_json(request)?;
        self.with(|db| Ok(db.answer_sync(&request)?.to_json()))
    }

    /// Starts a sync with another copy. Send `syncer.request().to_json()` there, and give its
    /// answer to `sync_step`. A binding whose requests are asynchronous syncs this way.
    pub fn start_sync(&self) -> Result<Syncer> {
        self.with(|db| db.start_sync())
    }

    /// Merges in `reply`, the answer to `syncer.request()`. While the step has no
    /// `same`, send `syncer.request()` again.
    pub fn sync_step(&self, syncer: &mut Syncer, reply: &Json) -> Result<SyncStep> {
        let reply = SyncReply::from_json(reply)?;
        self.with(|db| db.sync_step(syncer, &reply))
    }

    /// Releases the file, so that it can be opened again. Every later call on this
    /// database, from any handle to it, fails. Closing a closed database does nothing.
    pub fn close(&self) -> Result<()> {
        let mut inner = self.inner.borrow_mut();
        if inner.open.is_some() {
            return invalid("a transaction is running: close the database after its function returns");
        }
        inner.db = None;
        Ok(())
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

/// Ends the open transaction when `transaction` is done with it. Whatever the transaction wrote and
/// did not commit is dropped.
struct Ending<'d>(&'d RefCell<Inner>);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().open = None;
    }
}

/// What a `transaction` function is given. It works only until that function returns. Its reads
/// see its own writes.
#[derive(Clone)]
pub struct Transaction {
    /// Weak, so a `Transaction` that the other language still holds does not keep a closed
    /// database's file open.
    inner: Weak<RefCell<Inner>>,
    number: u32,
}

impl Transaction {
    /// Resumes the open transaction for `run`, then suspends it again with what `run` wrote.
    fn within<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        let ended = "this transaction has ended: a `tx` works only until its function returns";
        let Some(inner) = self.inner.upgrade() else {
            return invalid(ended);
        };
        let inner = &mut *inner.borrow_mut();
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
