// The calls that only a Rust program needs. The engine is for TypeScript today, so they live here,
// where the tests and benchmarks use them. To support Rust, move them back into the engine: the
// traits' methods onto `Db` and `Tx`, and the files into `file.rs`.
use std::cell::RefCell;

use starlingdb::file::{File, Storage};
use starlingdb::{Changed, Db, Query, Result, SYNC_BUDGET_BYTES, SyncReply, SyncRequest, Tx, Values};

/// A file held in memory that starts with `bytes`.
pub fn file_of(bytes: Vec<u8>) -> File {
    File::from_storage(Box::new(Memory(RefCell::new(bytes))), "the file in memory")
}

/// `Db` as a Rust program uses it.
pub trait RustDb: Sized {
    /// Opens the database in the file at `path`, and creates the file if there is none. See
    /// `Db::open_file` for `device`.
    #[cfg(not(target_arch = "wasm32"))]
    fn open(path: impl AsRef<std::path::Path>, device: &str) -> Result<Self>;

    /// Opens an empty database in memory.
    fn in_memory(device: &str) -> Result<Self>;

    /// Opens a database held in memory from the bytes of a database file.
    fn from_bytes(bytes: Vec<u8>, device: &str) -> Result<Self>;

    /// Syncs with the copy that `exchange` reaches. `exchange` takes a request to that copy and
    /// brings back its `answer_sync`. `on_change` is called with the records that each answer changed
    /// here, after they are committed, so a sync that then fails has still told of them. Returns
    /// whether the two copies ended with the same records.
    ///
    /// They end the same unless either copy is written to while they sync, for example by another
    /// device syncing with the same server. Those records go with the next sync.
    fn sync(&mut self, exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>, on_change: impl FnMut(Vec<Changed>)) -> Result<bool>;

    /// Like `sync`, with requests of at most `budget_bytes`, for tests. `exchange` must answer
    /// with `answer_sync_within` and the same budget.
    fn sync_within(
        &mut self,
        budget_bytes: usize,
        exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>,
        on_change: impl FnMut(Vec<Changed>),
    ) -> Result<bool>;
}

impl RustDb for Db {
    #[cfg(not(target_arch = "wasm32"))]
    fn open(path: impl AsRef<std::path::Path>, device: &str) -> Result<Db> {
        Db::open_file(on_disk::open(path)?, device)
    }

    fn in_memory(device: &str) -> Result<Db> {
        Db::from_bytes(Vec::new(), device)
    }

    fn from_bytes(bytes: Vec<u8>, device: &str) -> Result<Db> {
        Db::open_file(file_of(bytes), device)
    }

    fn sync(&mut self, exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>, on_change: impl FnMut(Vec<Changed>)) -> Result<bool> {
        self.sync_within(SYNC_BUDGET_BYTES, exchange, on_change)
    }

    fn sync_within(
        &mut self,
        budget_bytes: usize,
        mut exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>,
        mut on_change: impl FnMut(Vec<Changed>),
    ) -> Result<bool> {
        let mut syncer = self.start_sync_within(budget_bytes)?;
        loop {
            let reply = exchange(syncer.request())?;
            let step = self.sync_step(&mut syncer, &reply)?;
            if !step.changed.is_empty() {
                on_change(step.changed);
            }
            if let Some(same) = step.same {
                return Ok(same);
            }
        }
    }
}

/// One record a query found.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Found {
    pub id: String,
    pub values: Values,
}

/// `Tx` as a Rust program uses it: reads that give Rust values, not JSON text.
pub trait RustTx {
    /// Returns the record's values, or `None` for a missing or deleted record.
    fn get(&mut self, collection: &str, id: &str) -> Result<Option<Values>>;

    /// Runs a query over the whole collection.
    fn query(&mut self, collection: &str, query: &Query) -> Result<Vec<Found>>;
}

impl RustTx for Tx<'_> {
    fn get(&mut self, collection: &str, id: &str) -> Result<Option<Values>> {
        let text = self.get_json(collection, id)?;
        Ok(text.map(|text| serde_json::from_str(&text).expect("a record is a JSON object")))
    }

    fn query(&mut self, collection: &str, query: &Query) -> Result<Vec<Found>> {
        let text = self.query_json(collection, query)?;
        Ok(serde_json::from_str(&text).expect("a query gives JSON rows"))
    }
}

struct Memory(RefCell<Vec<u8>>);

impl Storage for Memory {
    fn len_bytes(&self) -> Result<u64> {
        Ok(self.0.borrow().len() as u64)
    }

    fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize> {
        let bytes = self.0.borrow();
        let start = (offset_bytes as usize).min(bytes.len());
        let count = buffer.len().min(bytes.len() - start);
        buffer[..count].copy_from_slice(&bytes[start..start + count]);
        Ok(count)
    }

    fn write_all_at(&self, written: &[u8], offset_bytes: u64) -> Result<()> {
        let mut bytes = self.0.borrow_mut();
        let start = offset_bytes as usize;
        let end = start + written.len();
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        bytes[start..end].copy_from_slice(written);
        Ok(())
    }

    fn sync(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod on_disk {
    use std::fs::TryLockError;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    use std::path::Path;

    use starlingdb::file::{File, Storage};
    use starlingdb::{Error, Result};

    struct OnDisk(std::fs::File);

    /// Opens the file at `path` and locks it until it is dropped. If there is no file, it
    /// creates an empty one. A second open, from this process or another, fails with
    /// `Error::Busy`, so it cannot write over this one's commits. The lock is advisory, so it
    /// blocks only other opens through this function.
    pub fn open(path: impl AsRef<Path>) -> Result<File> {
        let path = path.as_ref();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(Error::Busy(format!(
                    "{} is already open; a database has one writer",
                    path.display()
                )));
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        Ok(File::from_storage(Box::new(OnDisk(file)), &path.display().to_string()))
    }

    impl Storage for OnDisk {
        fn len_bytes(&self) -> Result<u64> {
            Ok(self.0.metadata()?.len())
        }

        fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize> {
            let mut read = 0;
            while read < buffer.len() {
                let count = FileExt::read_at(&self.0, &mut buffer[read..], offset_bytes + read as u64)?;
                if count == 0 {
                    break;
                }
                read += count;
            }
            Ok(read)
        }

        fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()> {
            Ok(FileExt::write_all_at(&self.0, bytes, offset_bytes)?)
        }

        /// Uses fdatasync, as SQLite does on macOS with synchronous=FULL. On macOS, Rust's
        /// `sync_data` issues F_FULLFSYNC, which took 3 ms against about 45 µs for fdatasync.
        /// fdatasync survives an OS crash, but not power loss on a drive with a volatile cache.
        fn sync(&self) -> Result<()> {
            unsafe extern "C" {
                fn fdatasync(fd: i32) -> i32;
            }
            // SAFETY: fdatasync takes a file descriptor this file owns and keeps open.
            if unsafe { fdatasync(self.0.as_raw_fd()) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
    }
}
