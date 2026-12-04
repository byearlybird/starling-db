// The one file a store lives in, and the only code that differs by platform. Natively it is a file
// on disk. In a browser it is a file in the origin private file system (OPFS), opened through a
// `FileSystemSyncAccessHandle`. That handle reads and writes at an offset and returns when done,
// which the store needs. Browsers offer it only in dedicated workers. On both platforms it can
// instead be bytes in memory, gone when dropped, for tests and copies that need not last.
//
// Each implements the same few operations, `Storage`, so slots.rs is written once.
use std::cell::RefCell;

use crate::Result;

#[cfg(target_arch = "wasm32")]
pub use opfs::FileSystemSyncAccessHandle;

/// What a `File` asks of whatever holds its bytes: a file on disk, an OPFS file, memory, or, in
/// tests/simulation.rs, a disk in memory that loses and tears unsynced writes when it crashes.
pub trait Storage {
    fn len_bytes(&self) -> Result<u64>;
    /// Reads into `buffer` from `offset_bytes`; fewer bytes than it holds only at the end.
    fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize>;
    fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()>;
    fn set_len(&self, length_bytes: u64) -> Result<()>;
    /// Returns once everything written so far would survive a crash.
    fn sync(&self) -> Result<()>;
}

pub struct File {
    storage: Box<dyn Storage>,
    name: String,
}

impl File {
    /// A file whose bytes live in `storage`. `name` is what to call it in error messages.
    pub fn from_storage(storage: Box<dyn Storage>, name: &str) -> File {
        File {
            storage,
            name: name.into(),
        }
    }

    /// An empty file in memory, gone when it is dropped.
    pub fn in_memory() -> File {
        File::from_bytes(Vec::new())
    }

    /// A file in memory that starts as `bytes`.
    pub fn from_bytes(bytes: Vec<u8>) -> File {
        File::from_storage(Box::new(Memory(RefCell::new(bytes))), "the file in memory")
    }

    /// What to call the file in error messages.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn len_bytes(&self) -> Result<u64> {
        self.storage.len_bytes()
    }

    pub fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize> {
        self.storage.read_at(buffer, offset_bytes)
    }

    pub fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()> {
        self.storage.write_all_at(bytes, offset_bytes)
    }

    pub fn set_len(&self, length_bytes: u64) -> Result<()> {
        self.storage.set_len(length_bytes)
    }

    pub fn sync(&self) -> Result<()> {
        self.storage.sync()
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

    fn set_len(&self, length_bytes: u64) -> Result<()> {
        self.0.borrow_mut().resize(length_bytes as usize, 0);
        Ok(())
    }

    /// Nothing outlives the process, so there is nowhere further to put the bytes.
    fn sync(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::fs::TryLockError;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    use std::path::Path;

    use super::{File, Result, Storage};
    use crate::Error;

    impl File {
        /// Opens the file at `path`, creating it empty if there is none, and locks it until it is
        /// dropped: a second open, from this process or another, is refused as `Error::Busy` rather
        /// than left to write over this one's commits. The lock is advisory, so it holds off only
        /// other opens through this library.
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
            Ok(File::from_storage(Box::new(file), &path.display().to_string()))
        }
    }

    impl Storage for std::fs::File {
        fn len_bytes(&self) -> Result<u64> {
            Ok(self.metadata()?.len())
        }

        fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize> {
            let mut read = 0;
            while read < buffer.len() {
                let count = FileExt::read_at(self, &mut buffer[read..], offset_bytes + read as u64)?;
                if count == 0 {
                    break; // the end of the file
                }
                read += count;
            }
            Ok(read)
        }

        fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()> {
            Ok(FileExt::write_all_at(self, bytes, offset_bytes)?)
        }

        fn set_len(&self, length_bytes: u64) -> Result<()> {
            Ok(std::fs::File::set_len(self, length_bytes)?)
        }

        /// Uses fdatasync, as SQLite does on macOS with synchronous=FULL. Rust's `sync_data` issues
        /// F_FULLFSYNC there, which took 3 ms against about 45 µs for fdatasync. This survives an OS
        /// crash, but not power loss on a drive with a volatile cache.
        fn sync(&self) -> Result<()> {
            unsafe extern "C" {
                fn fdatasync(fd: i32) -> i32;
            }
            // SAFETY: fdatasync takes a file descriptor this file owns and keeps open.
            if unsafe { fdatasync(self.as_raw_fd()) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod opfs {
    use wasm_bindgen::prelude::*;

    use super::{File, Result, Storage};
    use crate::Error;

    #[wasm_bindgen]
    extern "C" {
        /// The browser's handle on an OPFS file, from `fileHandle.createSyncAccessHandle()` in a
        /// dedicated worker. While it is open, nothing else can open the file.
        pub type FileSystemSyncAccessHandle;

        #[wasm_bindgen(method, catch)]
        fn read(this: &FileSystemSyncAccessHandle, buffer: &mut [u8], options: &JsValue) -> std::result::Result<f64, JsValue>;
        #[wasm_bindgen(method, catch)]
        fn write(this: &FileSystemSyncAccessHandle, bytes: &[u8], options: &JsValue) -> std::result::Result<f64, JsValue>;
        #[wasm_bindgen(method, catch)]
        fn truncate(this: &FileSystemSyncAccessHandle, length_bytes: f64) -> std::result::Result<(), JsValue>;
        #[wasm_bindgen(method, catch)]
        fn flush(this: &FileSystemSyncAccessHandle) -> std::result::Result<(), JsValue>;
        #[wasm_bindgen(method, catch, js_name = getSize)]
        fn get_size(this: &FileSystemSyncAccessHandle) -> std::result::Result<f64, JsValue>;
        #[wasm_bindgen(method)]
        fn close(this: &FileSystemSyncAccessHandle);
    }

    /// A handle this library owns, so closes when it is dropped.
    struct Opfs(FileSystemSyncAccessHandle);

    /// The browser's own account of what went wrong, as an I/O error.
    fn failed(doing: &str, error: JsValue) -> Error {
        let reason = js_sys::Error::from(error).message();
        Error::Io(std::io::Error::other(format!("{doing} failed: {reason}")))
    }

    /// `{ at: <offset> }`. Offsets pass as JavaScript numbers, which are exact up to 2^53 bytes.
    fn at(offset_bytes: u64) -> JsValue {
        let options = js_sys::Object::new();
        js_sys::Reflect::set(&options, &"at".into(), &JsValue::from_f64(offset_bytes as f64)).expect("a plain object takes any property");
        options.into()
    }

    impl File {
        /// Takes over `handle`, which is closed when the file is dropped. `name` is what to call
        /// the file in error messages.
        pub fn from_handle(handle: FileSystemSyncAccessHandle, name: &str) -> File {
            File::from_storage(Box::new(Opfs(handle)), name)
        }
    }

    impl Storage for Opfs {
        fn len_bytes(&self) -> Result<u64> {
            Ok(self.0.get_size().map_err(|error| failed("reading the file's size", error))? as u64)
        }

        fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize> {
            let mut read = 0;
            while read < buffer.len() {
                let count = self
                    .0
                    .read(&mut buffer[read..], &at(offset_bytes + read as u64))
                    .map_err(|error| failed("reading", error))? as usize;
                if count == 0 {
                    break; // the end of the file
                }
                read += count;
            }
            Ok(read)
        }

        fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()> {
            let mut written = 0;
            while written < bytes.len() {
                let count = self
                    .0
                    .write(&bytes[written..], &at(offset_bytes + written as u64))
                    .map_err(|error| failed("writing", error))? as usize;
                if count == 0 {
                    return Err(Error::Io(std::io::Error::other("writing failed: the browser wrote no bytes")));
                }
                written += count;
            }
            Ok(())
        }

        fn set_len(&self, length_bytes: u64) -> Result<()> {
            self.0.truncate(length_bytes as f64).map_err(|error| failed("truncating", error))
        }

        /// Has the browser persist what was written. How far that goes is the browser's choice.
        fn sync(&self) -> Result<()> {
            self.0.flush().map_err(|error| failed("flushing", error))
        }
    }

    impl Drop for Opfs {
        /// Releases the browser's lock on the file, so it can be opened again.
        fn drop(&mut self) {
            self.0.close();
        }
    }
}
