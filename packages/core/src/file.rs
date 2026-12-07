// The only platform-specific code. In a browser, the file is a `FileSystemSyncAccessHandle` from
// OPFS (the origin private file system). It is the one browser API that reads and writes at an
// offset synchronously, which the store needs.
use std::cell::RefCell;

use crate::Result;

#[cfg(target_arch = "wasm32")]
pub use opfs::FileSystemSyncAccessHandle;

/// `Send` where a program has threads, so that a database can move between them. A browser has one
/// thread, and its file handle cannot leave it, so there this asks nothing.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send> MaybeSend for T {}

/// `Send` where a program has threads. A browser has one thread, so here this asks nothing.
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T> MaybeSend for T {}

/// The bytes a `File` lives in. Implement it to keep a database somewhere of your own.
pub trait Storage: MaybeSend {
    /// Gives the file's length in bytes.
    fn len_bytes(&self) -> Result<u64>;
    /// Reads into `buffer`, starting at `offset_bytes`. It reads fewer bytes than `buffer` holds
    /// only at the end of the file.
    fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize>;
    /// Writes all of `bytes` at `offset_bytes`, growing the file when they reach past its end.
    fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()>;
    /// Cuts or grows the file to `length_bytes`.
    fn set_len(&self, length_bytes: u64) -> Result<()>;
    /// Returns once everything written so far would survive a crash.
    fn sync(&self) -> Result<()>;
}

/// A database file. It is a file on disk, bytes in memory, or a host's [`Storage`].
pub struct File {
    storage: Box<dyn Storage>,
    name: String,
}

impl File {
    /// A file whose bytes live in `storage`. `name` names the file in error messages.
    pub fn from_storage(storage: Box<dyn Storage>, name: &str) -> File {
        File {
            storage,
            name: name.into(),
        }
    }

    /// Makes an empty file held in memory.
    pub fn in_memory() -> File {
        File::from_bytes(Vec::new())
    }

    /// Makes a file held in memory that starts with `bytes`.
    pub fn from_bytes(bytes: Vec<u8>) -> File {
        File::from_storage(Box::new(Memory(RefCell::new(bytes))), "the file in memory")
    }

    /// Gives the file's name, for error messages.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Gives the file's length in bytes.
    pub fn len_bytes(&self) -> Result<u64> {
        self.storage.len_bytes()
    }

    /// Reads into `buffer` from `offset_bytes`, and gives the number of bytes read.
    pub fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize> {
        self.storage.read_at(buffer, offset_bytes)
    }

    /// Writes all of `bytes` at `offset_bytes`.
    pub fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()> {
        self.storage.write_all_at(bytes, offset_bytes)
    }

    /// Cuts or grows the file to `length_bytes`.
    pub fn set_len(&self, length_bytes: u64) -> Result<()> {
        self.storage.set_len(length_bytes)
    }

    /// Makes every write so far durable.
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
        /// Opens the file at `path` and locks it until it is dropped. If there is no file, it
        /// creates an empty one. A second open, from this process or another, fails with
        /// `Error::Busy`, so it cannot write over this one's commits. The lock is advisory, so it
        /// blocks only other opens through this library.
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
                    break;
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

        /// Uses fdatasync, as SQLite does on macOS with synchronous=FULL. On macOS, Rust's
        /// `sync_data` issues F_FULLFSYNC, which took 3 ms against about 45 µs for fdatasync.
        /// fdatasync survives an OS crash, but not power loss on a drive with a volatile cache.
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
        /// From `fileHandle.createSyncAccessHandle()`. While it is open, nothing else can open the file.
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

    struct Opfs(FileSystemSyncAccessHandle);

    fn failed(doing: &str, error: JsValue) -> Error {
        let reason = js_sys::Error::from(error).message();
        Error::Io(std::io::Error::other(format!("{doing} failed: {reason}")))
    }

    /// Builds `{ at: <offset> }`. JavaScript numbers hold offsets exactly only up to 2^53.
    fn at(offset_bytes: u64) -> JsValue {
        let options = js_sys::Object::new();
        js_sys::Reflect::set(&options, &"at".into(), &JsValue::from_f64(offset_bytes as f64)).expect("a plain object takes any property");
        options.into()
    }

    impl File {
        /// Takes ownership of `handle`, which is closed when the file is dropped. `name` names the
        /// file in error messages.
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
                    break;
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

        /// Asks the browser to persist what was written. The browser decides how durable that is.
        fn sync(&self) -> Result<()> {
            self.0.flush().map_err(|error| failed("flushing", error))
        }
    }

    impl Drop for Opfs {
        /// Releases the browser's lock on the file.
        fn drop(&mut self) {
            self.0.close();
        }
    }
}
