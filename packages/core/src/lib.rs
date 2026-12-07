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
pub mod api;
pub mod db;
pub mod file;
pub mod hash;
pub mod mst;
pub mod query;
pub mod records;
pub mod slot_format;
pub mod slots;
pub mod sync;
pub mod text;
#[cfg(target_arch = "wasm32")]
pub mod wasm;

pub use db::{Change, ChangeDiff, Changed, Conflict, Db, Found, RecordDiff, Side, State, Tx};
pub use query::{Direction, Filter, Op, OrderBy, Query, Scalar};
pub use records::{Field, Record, Stamp, Values};
pub use slots::{SlotStore, Suspended, Transaction};
pub use sync::{MIN_SYNC_BUDGET_BYTES, SYNC_BUDGET_BYTES, SyncReply, SyncRequest, SyncSession, SyncStep, Synced};
pub use text::Text;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The file does not hold what it should: damaged, or not a starlingdb file.
    Damaged(String),
    /// A write failed earlier, so the store must be reopened.
    Unusable(String),
    /// The caller asked for something the store cannot do.
    Invalid(String),
    /// The file is open elsewhere, in this process or another. The file itself is fine. Opening it
    /// again works once the other user has closed it.
    Busy(String),
}

impl Error {
    /// Names the kind of error in one word, for code to tell errors apart by. Every language's API
    /// gives this same code, and a code never changes its meaning. More codes may be added.
    /// - `"io"`: the file could not be read or written
    /// - `"damaged"`: the file does not hold what it should
    /// - `"unusable"`: a write failed earlier, so the database must be opened again
    /// - `"invalid"`: the caller asked for something the database cannot do
    /// - `"busy"`: the file is open elsewhere
    pub fn code(&self) -> &'static str {
        match self {
            Error::Io(_) => "io",
            Error::Damaged(_) => "damaged",
            Error::Unusable(_) => "unusable",
            Error::Invalid(_) => "invalid",
            Error::Busy(_) => "busy",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Io(error) => write!(f, "{error}"),
            Error::Damaged(message) | Error::Unusable(message) | Error::Invalid(message) | Error::Busy(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
