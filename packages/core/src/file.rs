// The only platform-specific code. In a browser, the file is a `FileSystemSyncAccessHandle` from
// OPFS (the origin private file system). It is the one browser API that reads and writes at an
// offset synchronously, which the store needs.
use crate::Result;

#[cfg(target_arch = "wasm32")]
pub use opfs::FileSystemSyncAccessHandle;

/// The bytes a `File` lives in. Implement it to keep a database somewhere of your own.
pub trait Storage {
    /// Gives the file's length in bytes.
    fn len_bytes(&self) -> Result<u64>;
    /// Reads into `buffer`, starting at `offset_bytes`. It reads fewer bytes than `buffer` holds
    /// only at the end of the file.
    fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> Result<usize>;
    /// Writes all of `bytes` at `offset_bytes`, growing the file when they reach past its end.
    fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> Result<()>;
    /// Returns once everything written so far would survive a crash.
    fn sync(&self) -> Result<()>;
}

/// A database file, whose bytes live in a [`Storage`].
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

    /// Makes every write so far durable.
    pub fn sync(&self) -> Result<()> {
        self.storage.sync()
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
