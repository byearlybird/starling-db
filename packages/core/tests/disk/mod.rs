// A disk that fails and loses power, for the tests that crash.
use std::sync::{Arc, Mutex};

use starlingdb::file::Storage;

/// SplitMix64: small, and good enough to pick what happens next.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// A crash keeps or loses whole sectors, never part of one.
pub const SECTOR_BYTES: u64 = 512;

pub enum Unsynced {
    Write { offset_bytes: u64, bytes: Vec<u8> },
    SetLen(u64),
}

/// A file as a crash sees it. What has been synced is safe. Each write since then may be kept,
/// lost, or kept in only some of its sectors.
#[derive(Default)]
pub struct Disk {
    pub durable: Vec<u8>,
    pub unsynced: Vec<Unsynced>,
    /// What reads see: `durable` with `unsynced` applied.
    pub current: Vec<u8>,
    /// How many more writes, truncations and syncs succeed before the disk fails.
    pub fails_in: Option<u64>,
    /// Set by the failure. Every write after it fails too, until `crash`.
    pub failed: bool,
}

fn write_at(image: &mut Vec<u8>, offset_bytes: u64, bytes: &[u8]) {
    let end = offset_bytes as usize + bytes.len();
    if image.len() < end {
        image.resize(end, 0);
    }
    image[offset_bytes as usize..end].copy_from_slice(bytes);
}

impl Disk {
    fn fault(&mut self) -> starlingdb::Result<()> {
        match self.fails_in {
            _ if self.failed => {}
            Some(0) => self.failed = true,
            Some(left) => self.fails_in = Some(left - 1),
            None => {}
        }
        if self.failed {
            return Err(std::io::Error::other("the simulated disk failed").into());
        }
        Ok(())
    }

    /// Simulates power loss. Decides what became of each unsynced write, and leaves the disk working
    /// again.
    pub fn crash(&mut self, rng: &mut Rng) {
        let mut image = std::mem::take(&mut self.durable);
        // Sometimes lose everything unsynced, or keep all of it. Luck alone rarely gives these two cases.
        let fate_of_all = rng.below(4);
        for unsynced in self.unsynced.drain(..) {
            let fate = if fate_of_all < 2 { fate_of_all } else { rng.below(3) };
            match unsynced {
                _ if fate == 0 => {}
                Unsynced::SetLen(length_bytes) => image.resize(length_bytes as usize, 0),
                Unsynced::Write { offset_bytes, bytes } if fate == 1 => write_at(&mut image, offset_bytes, &bytes),
                Unsynced::Write { offset_bytes, bytes } => {
                    let mut start = 0;
                    while start < bytes.len() {
                        let at = offset_bytes + start as u64;
                        let sector_end = (at / SECTOR_BYTES + 1) * SECTOR_BYTES;
                        let end = bytes.len().min(start + (sector_end - at) as usize);
                        if rng.chance(50) {
                            write_at(&mut image, at, &bytes[start..end]);
                        }
                        start = end;
                    }
                }
            }
        }
        self.current = image.clone();
        self.durable = image;
        self.fails_in = None;
        self.failed = false;
    }
}

pub struct Handle(pub Arc<Mutex<Disk>>);

impl Storage for Handle {
    fn len_bytes(&self) -> starlingdb::Result<u64> {
        Ok(self.0.lock().unwrap().current.len() as u64)
    }

    fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> starlingdb::Result<usize> {
        let disk = self.0.lock().unwrap();
        let from = disk.current.len().min(offset_bytes as usize);
        let count = buffer.len().min(disk.current.len() - from);
        buffer[..count].copy_from_slice(&disk.current[from..from + count]);
        Ok(count)
    }

    fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> starlingdb::Result<()> {
        let mut disk = self.0.lock().unwrap();
        let fault = disk.fault();
        // A write that fails may still have reached the disk in part. `crash` decides.
        disk.unsynced.push(Unsynced::Write {
            offset_bytes,
            bytes: bytes.to_vec(),
        });
        fault?;
        write_at(&mut disk.current, offset_bytes, bytes);
        Ok(())
    }

    fn set_len(&self, length_bytes: u64) -> starlingdb::Result<()> {
        let mut disk = self.0.lock().unwrap();
        let fault = disk.fault();
        disk.unsynced.push(Unsynced::SetLen(length_bytes));
        fault?;
        disk.current.resize(length_bytes as usize, 0);
        Ok(())
    }

    fn sync(&self) -> starlingdb::Result<()> {
        let mut disk = self.0.lock().unwrap();
        disk.fault()?;
        disk.durable = disk.current.clone();
        disk.unsynced.clear();
        Ok(())
    }
}
