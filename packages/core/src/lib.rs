//! starlingdb is a local-first database stored in one file. Its records merge with those of any
//! other copy.
//!
//! Each layer uses only the ones above it in this list:
//! - `mst`: a Merkle search tree. Equal contents have equal root hashes, and differences are cheap to find
//! - `file`: the one file that holds a store. It is on disk natively, and in OPFS in a browser
//! - `slots`, `slot_format`: the tree's layout in that file, with transactions (`SlotStore`)
//! - `records`: what a record is, its encoding, and the rule that merges two copies
//! - `query`: filters, ordering and counts over records
//! - `db`: collections of records in a store: writes, queries and merging (`Db`)
//! - `sync`: how one copy syncs with another by comparing their trees, and the JSON of the sync messages
//! - `api`: `Db` as every language's binding exposes it: JSON in and out, behind a handle to share
//! - `wasm`: `api` as a JavaScript class, when built for a browser
//!
//! The API is `Db` and what it gives and takes, `api` for bindings, and `file` for a database kept
//! somewhere of your own. The modules under them (`mst`, `slots`, `slot_format`, `hash`, `text`)
//! are reachable for this crate's own tests and benchmarks. They are not part of the API, and may
//! change in any release.
//!
//! ```
//! use serde_json::json;
//! use starlingdb::{Db, Query};
//!
//! let mut laptop = Db::in_memory("laptop")?;
//! let mut tx = laptop.begin();
//! tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false }))?;
//! tx.commit()?;
//!
//! // Another copy, written to on its own.
//! let mut phone = Db::from_bytes(laptop.to_bytes()?, "phone")?;
//! let mut tx = phone.begin();
//! tx.update("todos", "t1", json!({ "done": true }))?;
//! tx.commit()?;
//!
//! // The copies merge in any order, and then hold the same records.
//! laptop.merge_from(&mut phone)?;
//! assert_eq!(laptop.root(), phone.root());
//! let done = laptop.begin().query("todos", &Query::parse(&json!({ "where": { "done": true } }))?)?;
//! assert_eq!(done[0].id, "t1");
//! # Ok::<(), starlingdb::Error>(())
//! ```
#![warn(missing_docs)]

pub mod api;
/// The database: [`Db`], its transaction [`Tx`], and what merges and diffs give back.
pub mod db;
/// The file a database reads and writes, and the [`Storage`](file::Storage) a host supplies for one.
pub mod file;
/// Queries: a [`Filter`], an order, a limit, and how they parse from JSON.
pub mod query;
/// Records as text: fields, stamps, and how two versions of a record merge.
pub mod records;
/// The sync protocol: the requests one copy sends and the replies another gives.
pub mod sync;
#[cfg(target_arch = "wasm32")]
#[allow(missing_docs)]
pub mod wasm;

// Not part of the API. See the top of this file.
#[doc(hidden)]
#[allow(missing_docs)]
pub mod hash;
#[doc(hidden)]
#[allow(missing_docs)]
pub mod mst;
#[doc(hidden)]
#[allow(missing_docs)]
pub mod slot_format;
#[doc(hidden)]
#[allow(missing_docs)]
pub mod slots;
#[doc(hidden)]
#[allow(missing_docs)]
pub mod text;

pub use db::{Change, Changed, Conflict, Db, DecodedDiff, Found, RecordDiff, Side, State, Tx};
pub use query::{Direction, Filter, Op, OrderBy, Query, Scalar};
pub use records::{Field, Record, RecordChange, Stamp, Values};
pub use sync::{MIN_SYNC_BUDGET_BYTES, SYNC_BUDGET_BYTES, SYNC_VERSION, SyncReply, SyncRequest, Synced, Syncer};
// One round of a sync, for tests that step through rounds. Apps use `Db::sync` or `Db::start_sync`.
#[doc(hidden)]
pub use sync::{SyncSession, SyncStep};

/// Why a call failed. `code` names the kind in one word, the same in every language's API.
///
/// More kinds may be added, so a `match` on this needs a `_` arm.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The file could not be read or written.
    Io(std::io::Error),
    /// The file, or a record from another copy, does not hold what it should: damaged, or not
    /// starlingdb's.
    Damaged(String),
    /// A write failed earlier, so the store must be reopened.
    Unusable(String),
    /// The caller asked for something the store cannot do, such as a query it cannot read.
    Invalid(String),
    /// An insert named an ID that a live record already has.
    Exists(String),
    /// An update or a delete named a record that this copy has never held.
    NotFound(String),
    /// A write named an ID that was deleted. A deleted ID is never used again.
    Deleted(String),
    /// The file is open elsewhere, in this process or another. The file itself is fine. Opening it
    /// again works once the other user has closed it.
    Busy(String),
    /// A sync request is of a later version than this copy reads. Update the copy that answers.
    Version(String),
    /// The database was closed, so it must be opened again.
    Closed(String),
}

impl Error {
    /// Names the kind of error in one word, for code to tell errors apart by. Every language's API
    /// gives this same code, and a code never changes its meaning. More codes may be added.
    /// - `"io"`: the file could not be read or written
    /// - `"damaged"`: the file, or a record from another copy, does not hold what it should
    /// - `"unusable"`: a write failed earlier, so the database must be opened again
    /// - `"invalid"`: the caller asked for something the database cannot do
    /// - `"exists"`: an insert named an ID that is in use
    /// - `"not-found"`: an update or a delete named a record that this copy has never held
    /// - `"deleted"`: a write named an ID that was deleted
    /// - `"busy"`: the file is open elsewhere
    /// - `"version"`: a sync request is of a later version than this copy reads
    /// - `"closed"`: the database was closed
    ///
    /// ```
    /// use starlingdb::{Db, Error};
    ///
    /// let mut db = Db::in_memory("laptop")?;
    /// let failed = db.begin().update("todos", "none", serde_json::json!({ "done": true }));
    /// assert_eq!(failed.unwrap_err().code(), "not-found");
    /// # Ok::<(), Error>(())
    /// ```
    pub fn code(&self) -> &'static str {
        match self {
            Error::Io(_) => "io",
            Error::Damaged(_) => "damaged",
            Error::Unusable(_) => "unusable",
            Error::Invalid(_) => "invalid",
            Error::Exists(_) => "exists",
            Error::NotFound(_) => "not-found",
            Error::Deleted(_) => "deleted",
            Error::Busy(_) => "busy",
            Error::Version(_) => "version",
            Error::Closed(_) => "closed",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Io(error) => write!(f, "{error}"),
            Error::Damaged(message)
            | Error::Unusable(message)
            | Error::Invalid(message)
            | Error::Exists(message)
            | Error::NotFound(message)
            | Error::Deleted(message)
            | Error::Busy(message)
            | Error::Version(message)
            | Error::Closed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => error.source(),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

/// What every fallible call in this crate returns.
pub type Result<T> = std::result::Result<T, Error>;
