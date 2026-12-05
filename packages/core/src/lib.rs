//! starlingdb: a local-first database in one file whose records merge with any other copy's.
//!
//! Each layer uses only the ones above it in this list:
//! - `mst`: a Merkle search tree, so equal contents have equal root hashes and differences are cheap to find
//! - `file`: the one file a store lives in: on disk natively, in OPFS in a browser
//! - `slots`, `slot_format`: the tree's layout in that file, with transactions (`SlotStore`)
//! - `records`: what a record is, its encoding, and the rule that merges two copies
//! - `query`: filters, ordering and counts over records
//! - `db`: collections of records in a store: writes, queries and merging (`Db`)
//! - `sync`: the rules by which one copy syncs with another, by comparing their trees, and their JSON
//! - `typed`: the same reads, writes and queries, checked against a Rust record type
//! - `wasm`: `Db` as a JavaScript class, when built for a browser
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
pub mod typed;
#[cfg(target_arch = "wasm32")]
pub mod wasm;

pub use db::{Change, Changed, Db, Found, RecordDiff, State, Tx};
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
    /// A write failed earlier; the store must be reopened.
    Unusable(String),
    /// The caller asked for something the store cannot do.
    Invalid(String),
    /// The file is open elsewhere, by this process or another. Nothing is wrong with it: opening
    /// it again once the other has closed it works.
    Busy(String),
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
