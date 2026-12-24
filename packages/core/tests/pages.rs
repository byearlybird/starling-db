// The file's tree on its own: transactions, crashes, reuse of pages, and damage.
#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use starlingdb::Error;
use starlingdb::file::File;
use starlingdb::hash::{Sum, record_hash};
use starlingdb::pages::{Each, LATER_PART, Pages, WHOLE};

mod disk;
use disk::{Disk, Handle, Rng};
#[allow(dead_code)]
mod support;
use support::rust::file_of;

const END: &[u8] = &[255];
const PAGE_BYTES: usize = 4096;
type Model = BTreeMap<Vec<u8>, Vec<u8>>;

fn open(disk: &Arc<Mutex<Disk>>) -> starlingdb::Result<Pages> {
    Pages::open(File::from_storage(Box::new(Handle(disk.clone())), "the disk"))
}

fn read(pages: &Pages, from: &[u8], to: &[u8]) -> starlingdb::Result<Model> {
    let mut found = Model::new();
    let mut last = Vec::new();
    let each: &mut Each = &mut |key, value| {
        assert!(last.as_slice() < key, "out of order");
        last = key.to_vec();
        found.insert(key.to_vec(), value.to_vec());
        Ok(true)
    };
    pages.scan(from, to, each)?;
    Ok(found)
}

/// What the sum of a range must be. Later parts of a record do not count.
fn sum_of(model: &Model, from: &[u8], to: &[u8]) -> Sum {
    let records = model
        .iter()
        .filter(|(key, value)| from <= key.as_slice() && key.as_slice() < to && value[0] == WHOLE);
    records.fold(Sum::default(), |sum, (key, value)| {
        sum.plus(Sum::of(&record_hash(key, &value[1..])))
    })
}

fn key(number: usize) -> Vec<u8> {
    format!("k{number:05}").into_bytes()
}

fn value(text: &str) -> Vec<u8> {
    [&[WHOLE], text.as_bytes()].concat()
}

/// Writes `count` random entries or removals, to the tree and to the model.
fn write(pages: &mut Pages, model: &mut Model, rng: &mut Rng, count: usize) -> starlingdb::Result<()> {
    // Removals come in bulk now and then, so that pages empty and join.
    let removals = if rng.chance(25) { 90 } else { 10 };
    let in_order = rng.chance(30);
    let start = rng.below(4000);
    for i in 0..count {
        let mut key = key(if in_order { (start + i) % 5000 } else { rng.below(5000) });
        if rng.chance(5) {
            key.extend([b'x'; 300]);
        }
        if rng.chance(removals) {
            pages.set(&key, None)?;
            model.remove(&key);
            continue;
        }
        let length = if count > 1000 || rng.chance(10) {
            rng.below(690)
        } else {
            rng.below(100)
        };
        let mut value = vec![rng.next() as u8; length + 1];
        value[0] = if rng.chance(10) { LATER_PART } else { WHOLE };
        pages.set(&key, Some(&value))?;
        model.insert(key, value);
    }
    Ok(())
}

fn check(pages: &Pages, model: &Model, rng: &mut Rng) {
    assert!(read(pages, &[], END).unwrap() == *model);
    for _ in 0..5 {
        let mut ends = [key(rng.below(5000)), key(rng.below(5000))];
        ends.sort();
        let [from, to] = &ends;
        assert_eq!(pages.sum(from, to).unwrap(), sum_of(model, from, to));
        let within = model
            .range(from.clone()..to.clone())
            .map(|(key, value)| (key.clone(), value.clone()));
        assert!(read(pages, from, to).unwrap() == within.collect());
        // Cuts are in order and within the range, and the parts add up to it.
        let mut parts = pages.cuts(from, to).unwrap();
        parts.insert(0, from.clone());
        parts.push(to.clone());
        assert!(from == to || parts.is_sorted_by(|a, b| a < b), "{parts:?}");
        let sums = parts.windows(2).map(|part| pages.sum(&part[0], &part[1]).unwrap());
        assert_eq!(sums.fold(Sum::default(), Sum::plus), sum_of(model, from, to));
    }
}

fn run(seed: u64) -> (usize, usize) {
    let mut rng = Rng(seed);
    let disk = Arc::new(Mutex::new(Disk::default()));
    let mut pages = open(&disk).unwrap();
    let mut model = Model::new();
    let (mut crashes, mut came_through) = (0, 0);
    for step in 0..60 {
        // The largest transactions hold more pages than a header lists, and more than the cache holds.
        let count = match rng.below(12) {
            0 => 3500,
            1 => 1500,
            2..5 => 200,
            _ => 1 + rng.below(5),
        };
        let crash = rng.chance(40);
        if crash {
            let within = [3, 30][rng.below(2)];
            disk.lock().unwrap().fails_in = Some(rng.below(within) as u64);
        }
        let mut next = model.clone();
        let mut result = write(&mut pages, &mut next, &mut rng, count / 2);
        if result.is_ok() && rng.chance(30) {
            // Set aside, the draft is out of sight. It can be taken up again.
            let draft = pages.suspend();
            assert!(read(&pages, &key(0), &key(500)).unwrap() == read_model(&model, 500));
            pages.resume(draft).unwrap();
        }
        if result.is_ok() {
            result = write(&mut pages, &mut next, &mut rng, count - count / 2);
        }
        if result.is_ok() && !crash {
            check(&pages, &next, &mut rng);
        }
        if result.is_ok() && rng.chance(20) {
            pages.discard();
        } else {
            result = result.and_then(|()| pages.commit());
            if result.is_ok() {
                model = next.clone();
            }
        }
        if crash {
            crashes += 1;
            if result.is_err() {
                assert!(matches!(pages.commit(), Err(Error::Unusable(_))), "it went on after a failed write");
            }
            drop(pages);
            disk.lock().unwrap().crash(&mut rng);
            pages = open(&disk).unwrap();
            // It holds every commit that returned, and all or nothing of the one that was cut off.
            let held = read(&pages, &[], END).unwrap();
            if held != model {
                assert!(
                    result.is_err() && held == next,
                    "seed {seed}, step {step}: neither the last commit nor the next"
                );
                came_through += 1;
                model = next;
            }
        }
        check(&pages, &model, &mut rng);
        assert_eq!(pages.committed_sum(), sum_of(&model, &[], END));
        pages.verify().unwrap();
    }
    (crashes, came_through)
}

/// A commit with more pages than a header lists, cut off at each of its writes in turn.
#[test]
fn a_large_commit_is_whole_or_not_there_wherever_it_is_cut_off() {
    let mut rng = Rng(1);
    let (mut before, mut after) = (Model::new(), Model::new());
    for i in 0..3000 {
        before.insert(key(i), value(&"a".repeat(600)));
        after.insert(key(i), value(&"b".repeat(600)));
    }
    let write = |pages: &mut Pages, model: &Model| {
        model.iter().try_for_each(|(key, value)| pages.set(key, Some(value)))?;
        pages.commit()
    };
    let made = Arc::new(Mutex::new(Disk::default()));
    write(&mut open(&made).unwrap(), &before).unwrap();
    let bytes = made.lock().unwrap().current.clone();
    for fails_in in 0.. {
        let mut cut_off = false;
        for _ in 0..8 {
            let disk = Arc::new(Mutex::new(Disk {
                current: bytes.clone(),
                durable: bytes.clone(),
                fails_in: Some(fails_in),
                ..Disk::default()
            }));
            cut_off = open(&disk).and_then(|mut pages| write(&mut pages, &after)).is_err();
            disk.lock().unwrap().crash(&mut rng);
            let pages = open(&disk).unwrap();
            pages.verify().unwrap();
            let held = read(&pages, &[], END).unwrap();
            assert!(held == after || (cut_off && held == before), "cut off at write {fails_in}");
        }
        if !cut_off {
            assert!(fails_in > 3, "it was never cut off");
            break;
        }
    }
}

fn read_model(model: &Model, below: usize) -> Model {
    model
        .range(key(0)..key(below))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[test]
fn a_crash_loses_no_commit_that_returned_and_keeps_no_part_of_another() {
    let seeds: Vec<u64> = match std::env::var("PAGES_SEED") {
        Ok(seed) => vec![seed.parse().expect("PAGES_SEED must be a number")],
        Err(_) => (0..24).collect(),
    };
    let threads: Vec<_> = seeds.chunks(seeds.len().div_ceil(4)).map(<[u64]>::to_vec).collect();
    let runs = threads
        .into_iter()
        .map(|seeds| std::thread::spawn(move || seeds.into_iter().map(run).collect::<Vec<_>>()));
    let runs: Vec<_> = runs.collect();
    let counts: Vec<_> = runs.into_iter().flat_map(|run| run.join().unwrap()).collect();
    let crashes: usize = counts.iter().map(|count| count.0).sum();
    let came_through: usize = counts.iter().map(|count| count.1).sum();
    // Both ends of a cut-off commit came up.
    assert!(
        counts.len() == 1 || (came_through > 0 && came_through < crashes),
        "{came_through} of {crashes}"
    );
}

fn in_memory() -> Pages {
    Pages::open(file_of(Vec::new())).unwrap()
}

#[test]
fn the_sum_depends_only_on_the_records() {
    let mut forwards = in_memory();
    let mut backwards = in_memory();
    let mut detour = in_memory();
    for i in 0..3000 {
        forwards.set(&key(i), Some(&value(&format!("value {i}")))).unwrap();
        let j = 2999 - i;
        backwards.set(&key(j), Some(&value(&format!("value {j}")))).unwrap();
        detour.set(&key(i * 2), Some(&value("to be written over or removed"))).unwrap();
        if i % 100 == 0 {
            backwards.commit().unwrap();
        }
    }
    detour.commit().unwrap();
    for i in 0..6000 {
        let value = value(&format!("value {i}"));
        detour.set(&key(i), (i < 3000).then_some(value.as_slice())).unwrap();
    }
    for pages in [&mut forwards, &mut backwards, &mut detour] {
        pages.commit().unwrap();
        pages.verify().unwrap();
    }
    assert!(forwards.committed_sum().fingerprint().is_some());
    assert_eq!(forwards.committed_sum(), backwards.committed_sum());
    assert_eq!(forwards.committed_sum(), detour.committed_sum());
    detour.set(&key(7), Some(&value("another"))).unwrap();
    detour.commit().unwrap();
    assert_ne!(forwards.committed_sum(), detour.committed_sum());
}

#[test]
fn replaced_pages_are_used_again() {
    let mut pages = in_memory();
    let rewrite = |pages: &mut Pages, round: usize, some: usize| {
        for i in (0..2000).step_by(some) {
            pages
                .set(&key(i), Some(&value(&format!("round {round:03} {}", "x".repeat(i % 200)))))
                .unwrap();
        }
        pages.commit().unwrap();
        pages.to_bytes().unwrap().len()
    };
    rewrite(&mut pages, 0, 1);
    // A commit cannot write over the pages of the last one. So the file holds about two trees.
    let settled = rewrite(&mut pages, 1, 1);
    let largest = (2..30).map(|round| rewrite(&mut pages, round, 1)).max().unwrap();
    assert!(largest <= settled + settled / 20, "the file grew from {settled} to {largest} bytes");
    let largest = (30..300).map(|round| rewrite(&mut pages, round, 97)).max().unwrap();
    assert!(largest <= settled + settled / 20, "the file grew from {settled} to {largest} bytes");
}

#[test]
fn records_added_in_order_fill_their_pages() {
    let mut pages = in_memory();
    for i in 0..5000 {
        pages.set(&key(i), Some(&value(&"x".repeat(100)))).unwrap();
    }
    pages.commit().unwrap();
    let (held, size) = (5000 * (6 + 101 + 4), pages.to_bytes().unwrap().len());
    assert!(size < held * 11 / 10 + 10 * PAGE_BYTES, "{size} bytes for {held}");
}

#[test]
fn a_draft_is_refused_once_pages_were_written() {
    let mut pages = in_memory();
    pages.set(b"a", Some(&value("1"))).unwrap();
    let draft = pages.suspend();
    // Another transaction that writes nothing to the file does no harm.
    pages.set(b"b", Some(&value("2"))).unwrap();
    pages.discard();
    pages.resume(draft).unwrap();
    let draft = pages.suspend();
    pages.set(b"b", Some(&value("2"))).unwrap();
    pages.commit().unwrap();
    assert!(matches!(pages.resume(draft), Err(Error::Invalid(_))));
    assert_eq!(read(&pages, &[], END).unwrap().len(), 1);
}

/// The bytes of a file after these two commits, and one that it reads as if one of them were lost.
fn two_commits() -> Vec<u8> {
    let mut pages = in_memory();
    for text in ["first", "second"] {
        pages.set(b"key", Some(&value(text))).unwrap();
        pages.commit().unwrap();
    }
    pages.to_bytes().unwrap()
}

#[test]
fn losing_either_header_leaves_the_commit_in_the_other() {
    // As a drive with pages of 16 KB may lose them.
    const DRIVE_PAGE_BYTES: usize = 16 * 1024;
    for (lost, surviving) in [(0, "first"), (1, "second")] {
        let mut bytes = two_commits();
        bytes[lost * DRIVE_PAGE_BYTES..(lost + 1) * DRIVE_PAGE_BYTES].fill(0xff);
        let pages = Pages::open(file_of(bytes)).unwrap();
        assert_eq!(read(&pages, &[], END).unwrap()[b"key".as_slice()], value(surviving));
        pages.verify().unwrap();
    }
}

#[test]
fn a_file_cut_off_while_it_was_made_is_empty_and_another_file_is_refused() {
    let made = in_memory().to_bytes().unwrap();
    assert_eq!(made.len(), PAGE_BYTES);
    for (from, to) in [(0, 0), (0, 512), (512, 4096), (0, 4096)] {
        let mut bytes = made.clone();
        bytes[from..to].fill(0);
        for bytes in [bytes.clone(), bytes[..to].to_vec()] {
            let mut pages = Pages::open(file_of(bytes)).unwrap();
            pages.set(b"key", Some(&value("text"))).unwrap();
            pages.commit().unwrap();
        }
    }
    for other in [
        b"not a database".to_vec(),
        vec![1; PAGE_BYTES],
        vec![0; 9 * PAGE_BYTES],
        b"%PDF".repeat(9000),
    ] {
        assert!(matches!(Pages::open(file_of(other)), Err(Error::Damaged(_))));
    }
}

#[test]
fn damage_is_found_where_it_is_read_and_by_verify() {
    let mut pages = in_memory();
    for i in 0..2000 {
        pages.set(&key(i), Some(&value(&"x".repeat(50)))).unwrap();
    }
    pages.commit().unwrap();
    // Another commit, so that opening does not read the pages of the first one to check they arrived.
    pages.set(&key(1999), Some(&value("last"))).unwrap();
    pages.commit().unwrap();
    let mut bytes = pages.to_bytes().unwrap();
    // Among the first pages written, far from the last key.
    let at = 9 * PAGE_BYTES + 1000;
    bytes[at] ^= 1;

    let pages = Pages::open(file_of(bytes)).unwrap();
    assert_eq!(read(&pages, &key(1999), END).unwrap().len(), 1);
    for error in [read(&pages, &[], END).map(drop).unwrap_err(), pages.verify().unwrap_err()] {
        assert!(matches!(error, Error::Damaged(_)), "{error}");
        assert!(error.to_string().contains(&format!("byte {}", 9 * PAGE_BYTES)), "{error}");
    }
}

#[test]
fn verify_reads_the_file_and_not_the_cache() {
    let disk = Arc::new(Mutex::new(Disk::default()));
    let mut pages = open(&disk).unwrap();
    for i in 0..1000 {
        pages.set(&key(i), Some(&value(&"x".repeat(50)))).unwrap();
    }
    pages.commit().unwrap();
    assert_eq!(read(&pages, &[], END).unwrap().len(), 1000);
    pages.verify().unwrap();
    disk.lock().unwrap().current[9 * PAGE_BYTES + 1000] ^= 1;
    assert!(matches!(pages.verify(), Err(Error::Damaged(_))));
}
