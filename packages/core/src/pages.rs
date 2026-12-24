// A sorted map of bytes in one file: a copy-on-write B+tree of 4 KB pages.
//
//   page 0 and 4   the two headers, written in turn
//   page 8...      tree pages. A page that the newest header does not reach is free.
//
// A header: <checksum> "starldb2" <commit> <root> <count> (<page> <checksum>)...
// A page:   <checksum> <level> <count> <start of each cell, and the end> (<key length> <key> <value>)...
// Numbers are little-endian, and all start at a fixed place or right after what is before them.
//
// Level 0 pages hold the entries. In the pages above, a value is the number of the page that holds
// the keys from that key up to the next one, and the sum of the records there (`Sum`). A write
// rewrites the pages on its path anyway, so it keeps their sums right for little. And the sum of any
// range of keys takes only the pages at the two ends of the range. The first key of a page above
// level 0 is left blank, because that page also takes any key before it.
//
// A commit writes its pages to free places, then a header over the older header, then syncs once.
// The header lists the pages with their checksums. So after a crash, a header whose pages did not
// all arrive is known to be bad, and the other header still reaches a whole tree. A commit with too
// many pages to list syncs them before it writes the header.
//
// The sync comes before `commit` returns, so a crash takes back no commit that returned. If it
// could, the device's next write would get the same stamp as the lost one, which another copy may
// already hold. A power cut still can, where the file's `sync` does not reach the drive itself. See
// file.rs.
//
// Free pages are not stored. Opening finds them by reading the pages above level 0.
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use xxhash_rust::xxh3::xxh3_64_with_seed;

use crate::file::File;
use crate::hash::{Sum, record_hash};
use crate::{Error, Result};

const PAGE: usize = 4096;
/// 16 KB apart, so that one bad write of a drive's own page spoils one header.
const HEADERS: [u32; 2] = [0, 4];
const FIRST: u32 = 8;
/// The last character is the version of the format.
const MAGIC: &[u8; 8] = b"starldb2";
const HEADER_BYTES: usize = 32;
const LISTED_BYTES: usize = 12;
const LISTED_MAX: usize = (PAGE - HEADER_BYTES) / LISTED_BYTES;
/// Pages kept in memory: 2 MB, as in SQLite's cache. A transaction may hold as many again.
const CACHED_MAX: usize = 500;
/// About a quarter of a page, so that every page has room for several entries.
pub const ENTRY_MAX: usize = 1000;

/// The first byte of an entry's value says how the entry counts in the sums. The bytes after it are
/// a whole record, or the first part of one, after the record's hash, or a later part.
pub const WHOLE: u8 = 0;
pub const FIRST_PART: u8 = 1;
pub const LATER_PART: u8 = 2;

type Entry<'a> = (&'a [u8], &'a [u8]);
/// The pages that take the place of one, each with the key it starts from.
type Parts = Vec<(Vec<u8>, u32)>;
/// Takes one entry, and returns whether to go on.
pub type Each<'a> = dyn FnMut(&[u8], &[u8]) -> Result<bool> + 'a;

#[derive(Clone)]
struct Page(Arc<[u8]>);

/// Each page by its number, with when it was last used.
type Cached = HashMap<u32, (u64, Page)>;

fn u16_at(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]).into()
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

/// A page's checksum also tells it from the same page written to another place.
fn checksum(at: u32, bytes: &[u8]) -> u64 {
    xxh3_64_with_seed(&bytes[8..], at.into())
}

fn sum_of_entry((key, value): Entry) -> Sum {
    match value[0] {
        WHOLE => Sum::of(&record_hash(key, &value[1..])),
        FIRST_PART => Sum::of(&value[1..33]),
        _ => Sum::default(),
    }
}

fn child_value(at: u32, sum: Sum) -> Vec<u8> {
    [&at.to_le_bytes(), sum.to_bytes().as_slice()].concat()
}

/// How much of a page some entries take.
fn size(entries: &[Entry]) -> usize {
    14 + entries.iter().map(|(key, value)| 4 + key.len() + value.len()).sum::<usize>()
}

fn shared_start(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

impl Page {
    fn new(level: u8, entries: &[Entry]) -> Page {
        let mut bytes = vec![0; PAGE];
        bytes[8] = level;
        bytes[10..12].copy_from_slice(&(entries.len() as u16).to_le_bytes());
        let mut at = 14 + 2 * entries.len();
        bytes[12..14].copy_from_slice(&(at as u16).to_le_bytes());
        for (i, (key, value)) in entries.iter().enumerate() {
            for part in [&(key.len() as u16).to_le_bytes(), *key, *value] {
                bytes[at..at + part.len()].copy_from_slice(part);
                at += part.len();
            }
            bytes[14 + 2 * i..16 + 2 * i].copy_from_slice(&(at as u16).to_le_bytes());
        }
        Page(bytes.into())
    }

    fn level(&self) -> u8 {
        self.0[8]
    }

    fn len(&self) -> usize {
        u16_at(&self.0, 10)
    }

    fn entry(&self, i: usize) -> Entry<'_> {
        let cell = &self.0[u16_at(&self.0, 12 + 2 * i)..u16_at(&self.0, 14 + 2 * i)];
        cell[2..].split_at(u16_at(cell, 0))
    }

    /// Where the value of an entry is in the page.
    fn value_at(&self, i: usize) -> usize {
        u16_at(&self.0, 14 + 2 * i) - self.entry(i).1.len()
    }

    fn entries(&self) -> Vec<Entry<'_>> {
        (0..self.len()).map(|i| self.entry(i)).collect()
    }

    fn child(&self, i: usize) -> u32 {
        u32_at(self.entry(i).1, 0)
    }

    /// The sum of the records in the entries from `start` to `end`.
    fn sum(&self, start: usize, end: usize) -> Sum {
        (start..end).fold(Sum::default(), |sum, i| {
            sum.plus(match self.level() {
                0 => sum_of_entry(self.entry(i)),
                _ => Sum::from_bytes(&self.entry(i).1[4..]),
            })
        })
    }

    /// How many keys sort before `key`.
    fn below(&self, key: &[u8]) -> usize {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let middle = (low + high) / 2;
            if self.entry(middle).0 < key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Which child holds `key`. The first child also holds every key before its own.
    fn child_of(&self, key: &[u8]) -> usize {
        let i = self.below(key);
        if i < self.len() && self.entry(i).0 == key {
            i
        } else {
            i.saturating_sub(1)
        }
    }
}

fn is_used(used: &[u64], at: u32) -> bool {
    used.get(at as usize / 64).is_some_and(|word| word >> (at % 64) & 1 == 1)
}

fn set_used(used: &mut Vec<u64>, at: u32, yes: bool) {
    let (word, bit) = (at as usize / 64, 1 << (at % 64));
    if word >= used.len() {
        used.resize(word + 1, 0);
    }
    if yes {
        used[word] |= bit;
    } else {
        used[word] &= !bit;
    }
}

/// A transaction's tree: the last commit's, until something is written. It borrows nothing, so it can
/// be set aside and taken up again.
#[derive(Default)]
pub struct Draft {
    /// 0 when the tree is empty.
    root: u32,
    sum: Sum,
    /// One bit for each page that this tree or the last commit's uses. Empty until the first write.
    used: Vec<u64>,
    /// No word of `used` before this one has a free page.
    first_free: usize,
    /// A free page to take first. A page that is changed again keeps its number, so its parent need
    /// not change.
    reuse: Option<u32>,
    /// Pages that are not in the file yet.
    dirty: BTreeMap<u32, Page>,
    /// Pages of the last commit that this tree does without.
    replaced: Vec<u32>,
    /// Whether some pages are in the file already, because there were too many to hold.
    spilled: bool,
    /// What `Pages::flushes` was when the draft was set aside.
    flushes: u64,
}

pub struct Pages {
    file: File,
    /// The last commit: its number, its tree and the pages that tree uses.
    commit: u64,
    root: u32,
    sum: Sum,
    used: Vec<u64>,
    /// The tree that reads and writes go to.
    draft: Draft,
    /// A clock that ticks at each read, and the pages in memory.
    cache: RefCell<(u64, Cached)>,
    /// How many times pages were written to free places.
    flushes: u64,
    failure: Option<String>,
}

impl Pages {
    /// Opens the tree in `file`. An empty file becomes an empty tree.
    pub fn open(file: File) -> Result<Pages> {
        let mut pages = Pages {
            file,
            commit: 0,
            root: 0,
            sum: Sum::default(),
            used: vec![(1 << FIRST) - 1],
            draft: Draft::default(),
            cache: RefCell::default(),
            flushes: 0,
            failure: None,
        };
        // A crash while the file was made leaves some of its first header, and zeros.
        let first = pages.header(0, 0, &[]);
        let mut start = [0; PAGE + 1];
        let read = pages.file.read_at(&mut start, 0)?;
        if read <= PAGE && start.iter().zip(&first).all(|(byte, made)| byte == made || *byte == 0) {
            pages.file.write_all_at(&first, 0)?;
            pages.file.sync()?;
        } else {
            pages.recover()?;
        }
        Ok(pages)
    }

    /// Moves to the newest commit whose pages all reached the file.
    fn recover(&mut self) -> Result<()> {
        let headers = HEADERS.map(|at| self.read_file(at).ok().filter(|page| &page.0[8..16] == MAGIC));
        let whole = |header: &&Page| {
            (0..u32_at(&header.0, 28) as usize)
                .map(|i| HEADER_BYTES + LISTED_BYTES * i)
                .all(|at| {
                    let page = self.read_file(u32_at(&header.0, at));
                    page.is_ok_and(|page| u64_at(&page.0, 0) == u64_at(&header.0, at + 4))
                })
        };
        let newest = headers.iter().flatten().filter(whole).max_by_key(|header| u64_at(&header.0, 16));
        let Some(newest) = newest else {
            return Err(Error::Damaged(format!(
                "{} has no intact header: it is damaged, or not a database of this version of starlingdb",
                self.file.name()
            )));
        };
        (self.commit, self.root) = (u64_at(&newest.0, 16), u32_at(&newest.0, 24));
        // Wipe the header of a commit that was cut off. Its pages may be written over from here on, and
        // it must not look whole again after another crash.
        if headers.iter().flatten().any(|header| u64_at(&header.0, 16) > self.commit) {
            self.file.write_all_at(&[0; PAGE], self.header_at(self.commit + 1))?;
        }
        // What is read from here on must survive a crash, and the commit may have been cut off just
        // before its sync.
        self.file.sync()?;
        if self.root != 0 {
            self.sum = self.sum_of(self.root)?;
            let mut used = std::mem::take(&mut self.used);
            self.mark(self.root, &mut used)?;
            self.used = used;
        }
        self.discard();
        Ok(())
    }

    fn mark(&self, at: u32, used: &mut Vec<u64>) -> Result<()> {
        set_used(used, at, true);
        let page = self.read(at)?;
        for i in 0..if page.level() == 0 { 0 } else { page.len() } {
            if page.level() == 1 {
                set_used(used, page.child(i), true);
            } else {
                self.mark(page.child(i), used)?;
            }
        }
        Ok(())
    }

    fn read_file(&self, at: u32) -> Result<Page> {
        let mut bytes: Arc<[u8]> = std::iter::repeat_n(0, PAGE).collect();
        let buffer = Arc::get_mut(&mut bytes).expect("nothing else holds the new buffer");
        let read = self.file.read_at(buffer, u64::from(at) * PAGE as u64)?;
        if read < PAGE || u64_at(&bytes, 0) != checksum(at, &bytes) {
            return Err(self.damaged(at, "its checksum is wrong"));
        }
        Ok(Page(bytes))
    }

    fn damaged(&self, at: u32, problem: &str) -> Error {
        let byte = u64::from(at) * PAGE as u64;
        Error::Damaged(format!("{} is damaged in the page at byte {byte}: {problem}", self.file.name()))
    }

    fn read(&self, at: u32) -> Result<Page> {
        if let Some(page) = self.draft.dirty.get(&at) {
            return Ok(page.clone());
        }
        {
            let (clock, pages) = &mut *self.cache.borrow_mut();
            *clock += 1;
            if let Some((used_at, page)) = pages.get_mut(&at) {
                *used_at = *clock;
                return Ok(page.clone());
            }
        }
        let page = self.read_file(at)?;
        self.keep(at, page.clone());
        Ok(page)
    }

    fn keep(&self, at: u32, page: Page) {
        let (clock, pages) = &mut *self.cache.borrow_mut();
        if pages.len() >= CACHED_MAX {
            // Drop the quarter used longest ago.
            let mut times: Vec<u64> = pages.values().map(|(used_at, _)| *used_at).collect();
            let (_, oldest_kept, _) = times.select_nth_unstable(CACHED_MAX / 4);
            pages.retain(|_, (used_at, _)| *used_at >= *oldest_kept);
        }
        *clock += 1;
        pages.insert(at, (*clock, page));
    }

    /// Gives `each` the entries with `from <= key < to`, in order, until it returns false.
    pub fn scan(&self, from: &[u8], to: &[u8], each: &mut Each) -> Result<()> {
        if self.draft.root != 0 {
            self.scan_page(self.draft.root, from, to, each)?;
        }
        Ok(())
    }

    fn scan_page(&self, at: u32, from: &[u8], to: &[u8], each: &mut Each) -> Result<bool> {
        let page = self.read(at)?;
        let (start, end) = match page.level() {
            0 => (page.below(from), page.below(to)),
            _ => (page.child_of(from), page.child_of(to) + 1),
        };
        for i in start..end {
            let (key, value) = page.entry(i);
            let more = match page.level() {
                0 => each(key, value)?,
                _ => self.scan_page(page.child(i), from, to, each)?,
            };
            if !more {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The sum of the last commit's records.
    pub fn committed_sum(&self) -> Sum {
        self.sum
    }

    /// The sum of the records with `from <= key < to`.
    pub fn sum(&self, from: &[u8], to: &[u8]) -> Result<Sum> {
        match self.draft.root {
            0 => Ok(Sum::default()),
            root => self.sum_in(root, from, to),
        }
    }

    fn sum_in(&self, at: u32, from: &[u8], to: &[u8]) -> Result<Sum> {
        let page = self.read(at)?;
        if page.level() == 0 {
            return Ok(page.sum(page.below(from), page.below(to)));
        }
        let (first, last) = (page.child_of(from), page.child_of(to));
        let mut sum = self.sum_in(page.child(first), from, to)?;
        if last > first {
            sum = sum.plus(page.sum(first + 1, last)).plus(self.sum_in(page.child(last), from, to)?);
        }
        Ok(sum)
    }

    fn sum_of(&self, at: u32) -> Result<Sum> {
        let page = self.read(at)?;
        Ok(page.sum(0, page.len()))
    }

    /// Keys that cut the range where this tree starts a new page. There are none if the range is in
    /// one page, and otherwise about as many as a page has children.
    pub fn cuts(&self, from: &[u8], to: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut cuts = Vec::new();
        if self.draft.root != 0 {
            self.cuts_in(self.draft.root, from, to, &mut cuts)?;
        }
        Ok(cuts)
    }

    fn cuts_in(&self, at: u32, from: &[u8], to: &[u8], cuts: &mut Vec<Vec<u8>>) -> Result<()> {
        const FEW: usize = 4;
        let page = self.read(at)?;
        if page.level() == 0 {
            return Ok(());
        }
        let (first, last) = (page.child_of(from), page.child_of(to));
        for i in first..=last {
            if i > first && page.entry(i).0 < to {
                cuts.push(page.entry(i).0.to_vec());
            }
            if last - first < FEW && page.level() > 1 {
                self.cuts_in(page.child(i), from, to, cuts)?;
            }
        }
        Ok(())
    }

    /// Sets `key`, or removes it when there is no value. After an error, nothing can be committed.
    pub fn set(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<()> {
        let result = self.try_set(key, value);
        self.note(&result);
        result
    }

    fn note(&mut self, result: &Result<()>) {
        if let Err(error) = result {
            self.failure = Some(error.to_string());
        }
    }

    fn try_set(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<()> {
        assert!(key.len() + value.map_or(0, <[u8]>::len) <= ENTRY_MAX, "an entry is too large");
        if self.draft.used.is_empty() {
            self.draft.used = self.used.clone();
        }
        if self.draft.root == 0 {
            if let Some(value) = value {
                self.draft.sum = sum_of_entry((key, value));
                self.draft.root = self.save(0, &[(key, value)], 0)[0].1;
            }
            return Ok(());
        }
        let level = self.read(self.draft.root)?.level();
        let Some((parts, change)) = self.set_in(self.draft.root, key, value)? else {
            return Ok(());
        };
        self.draft.sum = self.draft.sum.plus(change);
        self.draft.root = match parts.as_slice() {
            [] => 0,
            [(_, only)] => *only,
            _ => {
                let children = self.children_of(&parts)?;
                let entries: Vec<Entry> = children.iter().map(|(key, child)| (*key, child.as_slice())).collect();
                self.save(level + 1, &entries, 0)[0].1
            }
        };
        // A root with one child is not needed.
        while self.draft.root != 0
            && let page = self.read(self.draft.root)?
            && page.level() > 0
            && page.len() == 1
        {
            self.release(self.draft.root);
            self.draft.root = page.child(0);
        }
        if self.draft.dirty.len() >= CACHED_MAX {
            self.flush()?;
            self.draft.spilled = true;
        }
        Ok(())
    }

    /// The entries that stand for `parts` in the page above them.
    fn children_of<'p>(&self, parts: &'p Parts) -> Result<Vec<(&'p [u8], Vec<u8>)>> {
        parts
            .iter()
            .map(|(key, at)| Ok((key.as_slice(), child_value(*at, self.sum_of(*at)?))))
            .collect()
    }

    /// Sets `key` below the page `at`. Returns the pages that take its place, and what that adds to
    /// the sum. Gives `None` if there was nothing to remove.
    fn set_in(&mut self, at: u32, key: &[u8], value: Option<&[u8]>) -> Result<Option<(Parts, Sum)>> {
        let page = self.read(at)?;
        if page.level() == 0 {
            let mut entries = page.entries();
            let i = page.below(key);
            let old = entries.get(i).filter(|entry| entry.0 == key).copied();
            let sum_of = |entry: Option<Entry>| entry.map_or(Sum::default(), sum_of_entry);
            let change = sum_of(value.map(|value| (key, value))).minus(sum_of(old));
            match (old, value) {
                (Some(_), Some(value)) => entries[i].1 = value,
                (Some(_), None) => _ = entries.remove(i),
                (None, Some(value)) => entries.insert(i, (key, value)),
                (None, None) => return Ok(None),
            }
            self.release(at);
            return Ok(Some((self.save(0, &entries, i), change)));
        }
        let mut i = page.child_of(key);
        let Some((mut parts, change)) = self.set_in(page.child(i), key, value)? else {
            return Ok(None);
        };
        // The child is where it was, so it was in this draft already, and so is this page. Only the sum
        // changes, in place. Most writes of a large transaction end here.
        if parts.len() == 1 && parts[0].1 == page.child(i) && value.is_some() {
            let start = page.value_at(i) + 4;
            let sum = page.sum(i, i + 1).plus(change).to_bytes();
            let page = self.draft.dirty.entry(at).or_insert(page);
            Arc::make_mut(&mut page.0)[start..start + Sum::BYTES].copy_from_slice(&sum);
            return Ok(Some((vec![(Vec::new(), at)], change)));
        }
        let mut entries = page.entries();
        // How many of this page's children `parts` takes the place of.
        let mut taken = 1;
        if value.is_none()
            && entries.len() > 1
            && let [(_, only)] = parts[..]
        {
            // After a removal, a page that is mostly empty joins the one beside it, if both fit in one.
            let near = if i == 0 { 1 } else { i - 1 };
            let (small, beside) = (self.read(only)?, self.read(page.child(near))?);
            let sizes = [&small, &beside].map(|page| size(&page.entries()));
            if sizes[0] < PAGE / 4 && sizes[0] + sizes[1] + ENTRY_MAX < PAGE {
                let (left, right) = if i == 0 { (&small, &beside) } else { (&beside, &small) };
                i = i.min(near);
                taken = 2;
                let mut joined = left.entries();
                joined.extend(right.entries());
                if small.level() > 0 {
                    joined[left.len()].0 = entries[i + 1].0;
                }
                self.release(only);
                self.release(page.child(near));
                parts = self.save(small.level(), &joined, 0);
            }
        }
        if let Some(first) = parts.first_mut() {
            first.0 = entries[i].0.to_vec();
        }
        let children = match &parts[..] {
            // The sum of a page that only changed is worked out without reading the page.
            [(key, only)] if taken == 1 => vec![(key.as_slice(), child_value(*only, page.sum(i, i + 1).plus(change)))],
            _ => self.children_of(&parts)?,
        };
        entries.splice(i..i + taken, children.iter().map(|(key, child)| (*key, child.as_slice())));
        self.release(at);
        Ok(Some((
            self.save(page.level(), &entries, (i + parts.len()).saturating_sub(1)),
            change,
        )))
    }

    /// Saves entries as one page, or as more when they do not fit. `newest` is the place of the entry
    /// that was added or changed.
    fn save(&mut self, level: u8, entries: &[Entry], newest: usize) -> Parts {
        if entries.is_empty() {
            return Vec::new();
        }
        if size(entries) <= PAGE {
            let at = self.allocate();
            let mut entries = entries.to_vec();
            if level > 0 {
                entries[0].0 = b"";
            }
            self.draft.dirty.insert(at, Page::new(level, &entries));
            return vec![(Vec::new(), at)];
        }
        // Keys added in order fill their pages: when the new key is much more like the key before it
        // than the one after, the split is between the new key and the one after. Or it is before the
        // new key, when that is the last one. Other splits are in half.
        let shared = |a: usize, b: usize| entries.get(b).map_or(0, |b| shared_start(entries[a].0, b.0));
        let mut middle = if newest + 1 < entries.len() { newest + 1 } else { newest };
        if newest == 0 || shared(newest - 1, newest) <= 2 * shared(newest, newest + 1) {
            middle = entries.len() - 1;
            while middle > 1 && size(&entries[..middle]) > size(entries) / 2 {
                middle -= 1;
            }
        }
        let (left, right) = entries.split_at(middle);
        // At level 0, the shortest key that tells the two apart. It is all that the page above needs.
        let after = right[0].0;
        let start = match level {
            0 => &after[..shared_start(left[middle - 1].0, after) + 1],
            _ => after,
        };
        let mut parts = self.save(level, left, 0);
        let mut rest = self.save(level, right, 0);
        rest[0].0 = start.to_vec();
        parts.extend(rest);
        parts
    }

    fn allocate(&mut self) -> u32 {
        let draft = &mut self.draft;
        let at = draft.reuse.take().unwrap_or_else(|| {
            while draft.used.get(draft.first_free) == Some(&u64::MAX) {
                draft.first_free += 1;
            }
            let word = draft.used.get(draft.first_free).copied().unwrap_or(0);
            draft.first_free as u32 * 64 + word.trailing_ones()
        });
        set_used(&mut draft.used, at, true);
        self.cache.get_mut().1.remove(&at);
        at
    }

    fn release(&mut self, at: u32) {
        let draft = &mut self.draft;
        if is_used(&self.used, at) {
            draft.replaced.push(at); // the last commit still needs it
        } else {
            draft.dirty.remove(&at);
            set_used(&mut draft.used, at, false);
            draft.first_free = draft.first_free.min(at as usize / 64);
            draft.reuse = Some(at);
        }
    }

    /// Drops what was written since the last commit.
    pub fn discard(&mut self) {
        self.draft = Draft {
            root: self.root,
            sum: self.sum,
            ..Draft::default()
        };
    }

    /// Sets aside what was written since the last commit.
    pub fn suspend(&mut self) -> Draft {
        let draft = std::mem::take(&mut self.draft);
        self.discard();
        Draft {
            flushes: self.flushes,
            ..draft
        }
    }

    /// Takes up a draft again. Fails if pages were written since it was set aside, by a commit or by a
    /// transaction with many writes. Its tree may be built on pages that those have written over.
    pub fn resume(&mut self, draft: Draft) -> Result<()> {
        if draft.flushes != self.flushes {
            return Err(Error::Invalid(
                "the database was written to since this transaction was suspended; start it again".into(),
            ));
        }
        self.draft = draft;
        Ok(())
    }

    /// Writes the draft's pages, and returns the number and checksum of each.
    fn flush(&mut self) -> Result<Vec<(u32, u64)>> {
        self.flushes += 1;
        let mut listed = Vec::with_capacity(self.draft.dirty.len());
        // Pages that are side by side go in one write.
        let mut run: (u32, Vec<u8>) = (0, Vec::new());
        for (at, page) in std::mem::take(&mut self.draft.dirty) {
            if run.0 as usize + run.1.len() / PAGE != at as usize {
                self.file.write_all_at(&run.1, u64::from(run.0) * PAGE as u64)?;
                run = (at, Vec::new());
            }
            let sum = checksum(at, &page.0);
            listed.push((at, sum));
            run.1.extend(sum.to_le_bytes());
            run.1.extend_from_slice(&page.0[8..]);
            self.keep(at, page);
        }
        self.file.write_all_at(&run.1, u64::from(run.0) * PAGE as u64)?;
        Ok(listed)
    }

    /// Makes the draft the tree that the file holds. Writes nothing if nothing was changed.
    pub fn commit(&mut self) -> Result<()> {
        if let Some(failure) = &self.failure {
            return Err(Error::Unusable(format!(
                "{} is unusable after a failed write ({failure}); reopen it",
                self.file.name()
            )));
        }
        if self.draft.root == self.root {
            return Ok(());
        }
        let result = self.try_commit();
        self.note(&result);
        result
    }

    fn try_commit(&mut self) -> Result<()> {
        let mut listed = self.flush()?;
        if self.draft.spilled || listed.len() > LISTED_MAX {
            self.file.sync()?;
            listed.clear();
        }
        let next = self.commit + 1;
        let header = self.header(next, self.draft.root, &listed);
        self.file.write_all_at(&header, self.header_at(next))?;
        self.file.sync()?;
        let draft = std::mem::take(&mut self.draft);
        (self.commit, self.root, self.sum, self.used) = (next, draft.root, draft.sum, draft.used);
        for at in draft.replaced {
            set_used(&mut self.used, at, false);
            self.cache.get_mut().1.remove(&at);
        }
        self.discard();
        Ok(())
    }

    fn header_at(&self, commit: u64) -> u64 {
        u64::from(HEADERS[(commit % 2) as usize]) * PAGE as u64
    }

    fn header(&self, commit: u64, root: u32, listed: &[(u32, u64)]) -> Vec<u8> {
        let mut header = vec![0; 8];
        header.extend(MAGIC);
        header.extend(commit.to_le_bytes());
        header.extend(root.to_le_bytes());
        header.extend((listed.len() as u32).to_le_bytes());
        for (at, sum) in listed {
            header.extend(at.to_le_bytes());
            header.extend(sum.to_le_bytes());
        }
        header.resize(PAGE, 0);
        let sum = checksum(HEADERS[(commit % 2) as usize], &header);
        header[..8].copy_from_slice(&sum.to_le_bytes());
        header
    }

    /// The whole file as it is now.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = vec![0; self.file.len_bytes()? as usize];
        let read = self.file.read_at(&mut bytes, 0)?;
        bytes.truncate(read);
        Ok(bytes)
    }

    /// Reads every page of the last commit, and checks what the other calls take for granted: the
    /// order of the keys, the sums, and which pages are free.
    pub fn verify(&self) -> Result<()> {
        let mut reached: HashSet<u32> = (0..FIRST).collect();
        let mut last_key: Option<Vec<u8>> = None;
        let mut left = vec![(self.root, self.sum)];
        left.retain(|(root, _)| *root != 0);
        while let Some((at, sum)) = left.pop() {
            let page = self.read_file(at)?;
            if !reached.insert(at) {
                return Err(self.damaged(at, "two pages point at it"));
            }
            if page.sum(0, page.len()) != sum {
                return Err(self.damaged(at, "its records are not those that the page above it counted"));
            }
            if page.level() > 0 {
                let child = |i| (page.child(i), page.sum(i, i + 1));
                left.extend((0..page.len()).rev().map(child));
                continue;
            }
            for (key, _) in page.entries() {
                if last_key.as_deref().is_some_and(|last| last >= key) {
                    return Err(self.damaged(at, "its keys are out of order"));
                }
                last_key = Some(key.to_vec());
            }
        }
        let used: u32 = self.used.iter().map(|word| word.count_ones()).sum();
        if used as usize != reached.len() {
            return Err(Error::Damaged(format!(
                "{}: {used} pages are in use, not {}",
                self.file.name(),
                reached.len()
            )));
        }
        Ok(())
    }
}
