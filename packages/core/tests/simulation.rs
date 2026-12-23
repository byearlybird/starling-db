// Deterministic simulation. README.md describes what it checks. Nothing reads a clock, a real file
// or a thread, so a seed that fails fails the same way every time:
//
//   SIM_SEED=1234 cargo test --release --test simulation -- --nocapture    # replay one seed, with a trace
//   SIM_SEEDS=5000 cargo test --release --test simulation                  # more seeds than the default
//
// It also checks two things the README does not list. Two copies must have the same root hash
// exactly when their models hold the same records. And a state recovered after a crash must be no
// older than the last state that a later sync made durable.
// Native only. The browser build has its own tests in tests/web.rs.
#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value as Json, json};
use starlingdb::file::{File, Storage};
use starlingdb::records::{decode, encode};
use starlingdb::{
    Change, Changed, Db, Error, Field, Found, MIN_SYNC_BUDGET_BYTES, Query, Record, Stamp, State, SyncReply, SyncRequest, Syncer, Values,
};

/// SplitMix64: small, and good enough to pick what happens next.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// A crash keeps or loses whole sectors, never part of one.
const SECTOR_BYTES: u64 = 512;

enum Unsynced {
    Write { offset_bytes: u64, bytes: Vec<u8> },
    SetLen(u64),
}

/// A file as a crash sees it. What has been synced is safe. Each write since then may be kept,
/// lost, or kept in only some of its sectors.
#[derive(Default)]
struct Disk {
    durable: Vec<u8>,
    unsynced: Vec<Unsynced>,
    /// What reads see: `durable` with `unsynced` applied.
    current: Vec<u8>,
    syncs: u64,
    /// How many more writes, truncations and syncs succeed before the disk fails.
    fails_in: Option<u64>,
    /// Set by the failure. Every write after it fails too, until `crash`.
    failed: bool,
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
    fn crash(&mut self, rng: &mut Rng) {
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

struct Handle(Arc<Mutex<Disk>>);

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
        disk.syncs += 1;
        Ok(())
    }
}

type Key = (String, String);
type Records = BTreeMap<Key, Record>;

#[derive(Clone, Debug, Default, PartialEq)]
struct Model {
    records: Records,
}

const DEVICES: [&str; 3] = ["laptop", "phone", "tablet"];

/// The merge rule, written from its description. A deletion wins. Otherwise each field goes to the
/// higher counter, then the greater device, then the greater value.
fn merged(ours: Option<&Record>, theirs: &Record) -> Record {
    let (Record::Live(ours), Record::Live(theirs)) = (ours.unwrap_or(theirs), theirs) else {
        return Record::Deleted;
    };
    let rank = |field: &Field| (field.stamp.counter, field.stamp.device.clone(), field.value.to_string());
    let mut fields = ours.clone();
    for (name, theirs) in theirs {
        if fields.get(name).is_none_or(|ours| rank(theirs) > rank(ours)) {
            fields.insert(name.clone(), theirs.clone());
        }
    }
    Record::Live(fields)
}

fn merge_into(records: &mut Records, key: &Key, theirs: &Record) {
    let merged = merged(records.get(key), theirs);
    records.insert(key.clone(), merged);
}

fn stamped(values: &Values, counter: u64, device: &str) -> BTreeMap<String, Field> {
    let stamp = Stamp {
        counter,
        device: device.into(),
    };
    values
        .iter()
        .map(|(name, value)| {
            let field = Field {
                stamp: stamp.clone(),
                value: value.clone(),
            };
            (name.clone(), field)
        })
        .collect()
}

fn values_of(fields: &BTreeMap<String, Field>) -> Values {
    fields.iter().map(|(name, field)| (name.clone(), field.value.clone())).collect()
}

fn state_of(records: &Records, key: &Key) -> State {
    match records.get(key) {
        None => State::Absent,
        Some(Record::Deleted) => State::Deleted,
        Some(Record::Live(fields)) => State::Live(values_of(fields)),
    }
}

/// Every record as another store needs it to merge, in key order.
fn changes_of(records: &Records) -> Vec<Change> {
    let change = |((collection, id), record): (&Key, &Record)| Change {
        collection: collection.clone(),
        id: id.clone(),
        record: encode(record),
    };
    records.iter().map(change).collect()
}

const COLLECTIONS: [&str; 2] = ["lists", "todos"];

fn id_name(number: usize) -> String {
    format!("r{number:03}")
}

/// Whether the database answers as the model does, through everything it can be asked.
fn check(db: &mut Db, model: &Model, id_count: usize) -> Result<(), String> {
    // Every record, stamps and all.
    let changes = db.changes().map_err(|error| error.to_string())?;
    let expected = changes_of(&model.records);
    if changes != expected {
        let differing = changes.iter().zip(&expected).find(|(change, expected)| change != expected);
        return Err(match differing {
            Some((change, expected)) => format!("it holds {change:?}, expected {expected:?}"),
            None => format!("it holds {} records, expected {}", changes.len(), expected.len()),
        });
    }
    let mut tx = db.begin();
    for collection in COLLECTIONS {
        let found = tx.query(collection, &Query::default()).map_err(|error| error.to_string())?;
        let of_collection = model.records.iter().filter(|((name, _), _)| name == collection);
        let live: Vec<Found> = of_collection
            .filter_map(|((_, id), record)| match record {
                Record::Live(fields) => Some(Found {
                    id: id.clone(),
                    values: values_of(fields),
                }),
                Record::Deleted => None,
            })
            .collect();
        if found != live {
            return Err(format!(
                "a query of {collection} found {} records, expected {}",
                found.len(),
                live.len()
            ));
        }
        for number in 0..id_count {
            let key = (collection.to_string(), id_name(number));
            let state = tx.state(&key.0, &key.1).map_err(|error| error.to_string())?;
            let expected = state_of(&model.records, &key);
            if state != expected {
                return Err(format!("{}/{} is {state:?}, expected {expected:?}", key.0, key.1));
            }
        }
    }
    Ok(())
}

/// Every record a database holds, stamps and all.
fn all_records(db: &mut Db) -> starlingdb::Result<Records> {
    let changes = db.changes()?;
    Ok(changes
        .into_iter()
        .map(|change| ((change.collection, change.id), decode(&change.record).unwrap()))
        .collect())
}

/// Every record, and each collection's live records as a query finds them.
type Snapshot = (Records, Vec<Vec<Found>>);

fn snapshot_of(model: &Model) -> Snapshot {
    let live = |collection: &str| -> Vec<Found> {
        let of_collection = model.records.iter().filter(|((name, _), _)| name == collection);
        of_collection
            .filter_map(|((_, id), record)| match record {
                Record::Live(fields) => Some(Found {
                    id: id.clone(),
                    values: values_of(fields),
                }),
                Record::Deleted => None,
            })
            .collect()
    };
    (model.records.clone(), COLLECTIONS.map(live).to_vec())
}

fn read_snapshot(db: &mut Db) -> starlingdb::Result<Snapshot> {
    let records = all_records(db)?;
    let mut tx = db.begin();
    let mut live = Vec::new();
    for collection in COLLECTIONS {
        live.push(tx.query(collection, &Query::default())?);
    }
    Ok((records, live))
}

/// Changes some bytes of a file, as a failing drive might, and says what it did.
fn damage(bytes: &mut [u8], rng: &mut Rng) -> String {
    let at = rng.below(bytes.len());
    match rng.below(3) {
        0 => {
            bytes[at] ^= 1 << rng.below(8);
            format!("a bit flipped in byte {at}")
        }
        1 => {
            let end = bytes.len().min(at + 1 + rng.below(64));
            for byte in &mut bytes[at..end] {
                *byte = rng.next() as u8;
            }
            format!("bytes {at} to {end} were overwritten")
        }
        _ => {
            let start = at - at % SECTOR_BYTES as usize;
            let end = bytes.len().min(start + SECTOR_BYTES as usize);
            bytes[start..end].fill(0);
            format!("bytes {start} to {end} were zeroed")
        }
    }
}

/// Damage to bytes already on disk, which no crash explains. A database checks every slot against
/// its checksum each time it reads it. So a damaged file must refuse to open, refuse to be read, or
/// give back exactly the records it held. Those may be the records as of the commit before the last.
/// Opening falls back to the older meta when the newer one, or a slot it points at, is damaged.
fn check_damage_is_noticed(world: &mut World) {
    for r in 0..world.replicas.len() {
        // One last commit, so the state the older meta holds is known as well.
        let before = world.replicas[r].model().clone();
        let mut last = before.clone();
        last.records.insert(("lists".into(), "last".into()), Record::Deleted);
        let mut tx = world.replicas[r].db().begin();
        // A record this copy has never held cannot be deleted, so make it first.
        if !before.records.contains_key(&("lists".into(), "last".into())) {
            tx.insert("lists", "last", json!({})).unwrap();
        }
        tx.delete("lists", "last").unwrap();
        let result = tx.commit();
        settle(world, r, result, last.clone());

        let replica = &mut world.replicas[r];
        replica.db.take().expect("open").close().unwrap();
        let intact = replica.disk.lock().unwrap().current.clone();
        replica.db = Some(open(&replica.disk, &replica.device).unwrap());
        let accepted = [snapshot_of(&last), snapshot_of(&before)];
        for _ in 0..10 {
            let mut bytes = intact.clone();
            let what = damage(&mut bytes, &mut world.rng);
            let disk = Arc::new(Mutex::new(Disk {
                durable: bytes.clone(),
                current: bytes,
                ..Disk::default()
            }));
            let read = open(&disk, &replica.device).and_then(|mut db| read_snapshot(&mut db));
            let outcome = match read {
                Err(Error::Damaged(_)) => "it refused to be read",
                Ok(snapshot) if snapshot == accepted[0] => "it read back whole",
                Ok(snapshot) if snapshot == accepted[1] => "it read back as of the commit before",
                Ok(_) => panic!("{}: {what}, and it read back records it never held", replica.device),
                Err(error) => panic!("{}: {what}, and reading failed some other way: {error}", replica.device),
            };
            if world.trace {
                eprintln!("    {}: {what}; {outcome}", replica.device);
            }
        }
    }
}

struct Replica {
    device: String,
    disk: Arc<Mutex<Disk>>,
    /// `None` only while a step has taken it out.
    db: Option<Db>,
    /// The states the database has acknowledged that a crash could still bring back, oldest first.
    /// Each comes with the disk's sync count when it was acknowledged. The last state is what the
    /// database holds now.
    states: Vec<(Model, u64)>,
}

impl Replica {
    fn model(&self) -> &Model {
        &self.states.last().expect("a replica always has a state").0
    }

    fn db(&mut self) -> &mut Db {
        self.db.as_mut().expect("the database is open between steps")
    }

    /// Drops the states a crash can no longer bring back. Those are all the states older than the
    /// newest state that the disk has synced since acknowledging it.
    fn forget_superseded(&mut self) {
        let syncs = self.disk.lock().unwrap().syncs;
        while self.states.len() > 1 && self.states[1].1 < syncs {
            self.states.remove(0);
        }
    }
}

/// One half of a sync between two replicas, on its way. Each message names the sync it belongs to
/// and its step in that sync, as an app pairs each answer with the request it awaits.
#[derive(Clone)]
enum Message {
    /// A request from replica `asker` for replica `answerer`.
    Request {
        asker: usize,
        answerer: usize,
        sync: u64,
        step: u64,
        request: SyncRequest,
    },
    /// The answer on its way back.
    Reply {
        asker: usize,
        answerer: usize,
        sync: u64,
        step: u64,
        reply: SyncReply,
    },
}

/// A sync that replica `asker` is in the middle of with `answerer`: which sync it is, and which step
/// it waits on.
struct Syncing {
    asker: usize,
    answerer: usize,
    sync: u64,
    step: u64,
    syncer: Syncer,
}

struct World {
    rng: Rng,
    replicas: Vec<Replica>,
    /// Requests and answers on their way.
    network: Vec<Message>,
    /// The syncs under way. An answer to any other sync, or to an earlier step, is one the asker has
    /// given up waiting for. The asker drops it.
    syncing: Vec<Syncing>,
    syncs_begun: u64,
    id_count: usize,
    trace: bool,
}

fn open(disk: &Arc<Mutex<Disk>>, device: &str) -> starlingdb::Result<Db> {
    let file = File::from_storage(Box::new(Handle(disk.clone())), &format!("{device}'s disk"));
    Db::open_file(file, device)
}

/// Takes in how a write to replica `r` ended. `next` is what the replica holds if the write took
/// hold.
fn settle(world: &mut World, r: usize, result: starlingdb::Result<()>, next: Model) {
    let replica = &mut world.replicas[r];
    let failed = replica.disk.lock().unwrap().failed;
    match result {
        Ok(()) => {
            assert!(!failed, "{} reported success over a failed write", replica.device);
            let syncs = replica.disk.lock().unwrap().syncs;
            if *replica.model() != next {
                replica.states.push((next, syncs));
            }
            replica.forget_superseded();
        }
        Err(Error::Io(_)) if failed => recover(world, r, Some(next)),
        Err(error) => panic!("{} refused a write the model allows: {error}", replica.device),
    }
}

/// Crashes replica `r` and reopens it. It must come back holding one of the states a crash could
/// leave. Those are the states in `states`, or `in_flight`: the state a write was moving to when the
/// disk failed.
fn recover(world: &mut World, r: usize, in_flight: Option<Model>) {
    let World {
        rng,
        replicas,
        id_count,
        trace,
        ..
    } = world;
    let replica = &mut replicas[r];
    // A crash runs no destructor. Dropping the database would sync it first, and lose nothing.
    std::mem::forget(replica.db.take());
    replica.forget_superseded();
    let mut db = loop {
        let mut disk = replica.disk.lock().unwrap();
        disk.crash(rng);
        // Sometimes the disk fails again while reopening.
        if rng.chance(25) {
            disk.fails_in = Some(rng.below(3) as u64);
        }
        drop(disk);
        match open(&replica.disk, &replica.device) {
            Ok(db) => break db,
            Err(Error::Io(_)) if replica.disk.lock().unwrap().failed => continue,
            Err(error) => panic!("{} did not reopen after a crash: {error}", replica.device),
        }
    };
    replica.disk.lock().unwrap().fails_in = None;

    let candidates: Vec<&Model> = replica.states.iter().map(|(model, _)| model).chain(&in_flight).collect();
    let mut problems = Vec::new();
    let mut recovered = None;
    let records = all_records(&mut db).unwrap();
    for (age, model) in candidates.iter().enumerate() {
        match check(&mut db, model, *id_count) {
            Ok(()) if records == model.records => recovered = Some((age, (*model).clone())),
            Ok(()) => problems.push("a field's stamp differs".into()),
            Err(problem) => problems.push(problem),
        }
    }
    let Some((age, recovered)) = recovered else {
        panic!(
            "{} came back from a crash holding none of the {} states it could: {problems:?}",
            replica.device,
            candidates.len()
        );
    };
    if *trace {
        let newest = candidates.len() - 1;
        eprintln!(
            "    {} crashed and came back at state {age}, where 0 is the oldest it could and {newest} the newest",
            replica.device
        );
    }
    // Opening syncs, so what it found is now durable.
    replica.states = vec![(recovered, 0)];
    replica.db = Some(db);
}

fn random_value(rng: &mut Rng) -> Json {
    match rng.below(9) {
        0 => Json::Null,
        1 => json!(rng.chance(50)),
        2 => json!(rng.below(1000)),
        3 => json!(rng.below(1000) as f64 / 8.0 - 60.0),
        4 => json!([rng.below(5), "tag"]),
        5 => json!({ "nested": rng.below(5) }),
        // Too long to sit in a tree node, so it gets a slot of its own.
        6 => json!(format!("{}", rng.below(10)).repeat(520 + rng.below(3000))),
        _ => json!(format!("text {}\n\"quoted\" é", rng.below(50))),
    }
}

fn random_values(rng: &mut Rng) -> Values {
    const FIELDS: [&str; 5] = ["title", "done", "n", "tags", "note"];
    let mut values = Values::new();
    for _ in 0..1 + rng.below(3) {
        values.insert(FIELDS[rng.below(FIELDS.len())].into(), random_value(rng));
    }
    values
}

/// One transaction of inserts, updates and deletes, some of which the database must refuse.
fn transact(world: &mut World, r: usize) {
    let World {
        rng, replicas, id_count, ..
    } = world;
    let replica = &mut replicas[r];
    let device = replica.device.clone();
    let mut next = replica.model().clone();
    let mut tx = replica.db.as_mut().expect("open").begin();
    let write_count = if rng.chance(20) { 10 + rng.below(60) } else { 1 + rng.below(4) };
    for _ in 0..write_count {
        let key = (COLLECTIONS[rng.below(2)].to_string(), id_name(rng.below(*id_count)));
        let (collection, id) = (&key.0, &key.1);
        let existing = next.records.get(&key).cloned();
        let (result, allowed) = match rng.below(10) {
            0..=3 => {
                let values = random_values(rng);
                let result = tx.insert(collection, id, Json::Object(values.clone()));
                if existing.is_none() {
                    next.records.insert(key.clone(), Record::Live(stamped(&values, 1, &device)));
                }
                (result, existing.is_none())
            }
            4..=7 => {
                let values = random_values(rng);
                let result = tx.update(collection, id, Json::Object(values.clone()));
                let Some(Record::Live(mut fields)) = existing else {
                    assert!(
                        matches!(result, Err(Error::NotFound(_) | Error::Deleted(_))),
                        "{device} updated {key:?}, which is not live"
                    );
                    continue;
                };
                let counter = fields.values().map(|field| field.stamp.counter).max().unwrap_or(0) + 1;
                fields.extend(stamped(&values, counter, &device));
                next.records.insert(key.clone(), Record::Live(fields));
                (result, true)
            }
            _ => {
                // A record this copy has never held cannot be deleted. Deleting twice is fine.
                if existing.is_some() {
                    next.records.insert(key.clone(), Record::Deleted);
                }
                (tx.delete(collection, id), existing.is_some())
            }
        };
        match result {
            Ok(()) => assert!(allowed, "{device} wrote to {key:?}, which the model refuses"),
            Err(Error::Exists(_) | Error::Deleted(_) | Error::NotFound(_)) if !allowed => {}
            Err(error) => panic!("{device} refused a write to {key:?} that the model allows: {error}"),
        }
        // A transaction reads its own writes.
        assert_eq!(tx.state(collection, id).unwrap(), state_of(&next.records, &key), "{device} {key:?}");
    }
    if rng.chance(15) {
        return; // dropped without committing: nothing changes
    }
    let result = tx.commit();
    settle(world, r, result, next);
}

/// A merge that succeeded must have reported exactly the records that differ between the model
/// before it and `next`, the model after it.
fn check_changed(world: &World, r: usize, result: starlingdb::Result<Vec<Changed>>, next: &Model) -> starlingdb::Result<()> {
    let mut reported: Vec<Key> = result?.into_iter().map(|record| (record.collection, record.id)).collect();
    reported.sort();
    let before = &world.replicas[r].model().records;
    let differing = next.records.iter().filter(|(key, record)| before.get(*key) != Some(*record));
    let expected: Vec<Key> = differing.map(|(key, _)| key.clone()).collect();
    assert_eq!(reported, expected, "the records replica {r} said a merge changed");
    Ok(())
}

/// Replica `r` merges in everything replica `from` holds, reading its file.
fn merge_from(world: &mut World, r: usize, from: usize) {
    let mut next = world.replicas[r].model().clone();
    for (key, record) in &world.replicas[from].model().records {
        merge_into(&mut next.records, key, record);
    }
    let mut other = world.replicas[from].db.take().expect("open");
    let result = world.replicas[r].db().merge_from(&mut other);
    let result = result.map(|changed| changed.into_iter().map(Into::into).collect());
    world.replicas[from].db = Some(other);
    let result = check_changed(world, r, result, &next);
    settle(world, r, result, next);
}

/// Replica `r` asks replica `to` to sync, and its first request sets out. The budget is small, so
/// that syncs take several steps and answers arrive out of order between them.
fn ask(world: &mut World, r: usize, to: usize) {
    let syncer = world.replicas[r].db().start_sync_within(MIN_SYNC_BUDGET_BYTES).unwrap();
    world.syncs_begun += 1;
    let sync = world.syncs_begun;
    world.network.push(Message::Request {
        asker: r,
        answerer: to,
        sync,
        step: 0,
        request: syncer.request().clone(),
    });
    // A replica that asks the same replica again gives up on its earlier sync.
    world.syncing.retain(|syncing| (syncing.asker, syncing.answerer) != (r, to));
    world.syncing.push(Syncing {
        asker: r,
        answerer: to,
        sync,
        step: 0,
        syncer,
    });
}

/// What `changes` make of `records` when merged in.
fn with_changes(model: &Model, changes: &[Change]) -> Model {
    let mut next = model.clone();
    for change in changes {
        merge_into(
            &mut next.records,
            &(change.collection.clone(), change.id.clone()),
            &decode(&change.record).unwrap(),
        );
    }
    next
}

/// Delivers a request or an answer, in no particular order. Now and then the message also stays
/// behind to arrive again. Whatever it sets off goes onto the network in turn. Returns the replica
/// it reached.
fn deliver(world: &mut World) -> Option<usize> {
    if world.network.is_empty() {
        return None;
    }
    let index = world.rng.below(world.network.len());
    let message = if world.rng.chance(25) {
        world.network[index].clone()
    } else {
        world.network.swap_remove(index)
    };
    match message {
        Message::Request {
            asker,
            answerer,
            sync,
            step,
            request,
        } => {
            // What the request brings is merged in; the rest is only read.
            let next = with_changes(world.replicas[answerer].model(), &request.changes);
            let size_before = world.replicas[answerer].db().size_bytes().unwrap();
            let answer = world.replicas[answerer].db().answer_sync_within(&request, MIN_SYNC_BUDGET_BYTES);
            if request.changes.is_empty() && answer.is_ok() {
                let size = world.replicas[answerer].db().size_bytes().unwrap();
                assert_eq!(size, size_before, "answering a request without records wrote to the file");
            }
            let (result, reply) = match answer {
                Ok(reply) => (Ok(()), Some(reply)),
                Err(error) => (Err(error), None),
            };
            settle(world, answerer, result, next);
            if let Some(reply) = reply {
                world.network.push(Message::Reply {
                    asker,
                    answerer,
                    sync,
                    step,
                    reply,
                });
            }
            Some(answerer)
        }
        Message::Reply {
            asker,
            answerer,
            sync,
            step,
            reply,
        } => {
            let awaited = |syncing: &Syncing| syncing.sync == sync && syncing.step == step;
            let Some(index) = world.syncing.iter().position(awaited) else {
                return None; // late, or twice: the asker no longer waits for it
            };
            let mut syncing = world.syncing.swap_remove(index);
            let next = with_changes(world.replicas[asker].model(), &reply.changes);
            let (result, more) = match world.replicas[asker].db().sync_step(&mut syncing.syncer, &reply) {
                Ok(step) => (Ok(step.changed), step.same.is_none()),
                Err(error) => (Err(error), false),
            };
            let result = check_changed(world, asker, result, &next);
            settle(world, asker, result, next);
            if more {
                syncing.step += 1;
                world.network.push(Message::Request {
                    asker,
                    answerer,
                    sync,
                    step: syncing.step,
                    request: syncing.syncer.request().clone(),
                });
                world.syncing.push(syncing);
            }
            Some(asker)
        }
    }
}

/// Replicas `r` and `other` sync, with nothing lost or late between them. Each ends holding what
/// both held.
fn sync(world: &mut World, r: usize, other: usize) {
    let next = with_changes(world.replicas[r].model(), &changes_of(&world.replicas[other].model().records));
    let next_other = with_changes(world.replicas[other].model(), &changes_of(&world.replicas[r].model().records));
    assert!(next == next_other, "the model's merge is not the same both ways");
    let mut answering = world.replicas[other].db.take().expect("open");
    let mut changed = Vec::new();
    let result = world.replicas[r]
        .db()
        .sync(|request| answering.answer_sync(request), |arrived| changed.extend(arrived));
    let result = result.map(|same| {
        assert!(same, "replicas {r} and {other} synced with no write between, and differ");
        changed
    });
    world.replicas[other].db = Some(answering);
    let result = check_changed(world, r, result, &next);
    settle(world, r, result, next);
    settle(world, other, Ok(()), next_other);
    let roots = [r, other].map(|replica| world.replicas[replica].db().root());
    assert_eq!(roots[0], roots[1], "replicas {r} and {other} differ after syncing");
}

/// Checks that the databases `written` answer as their models do, and that root hashes are equal
/// exactly when the records are.
fn check_world(world: &mut World, written: impl IntoIterator<Item = usize>) {
    let id_count = world.id_count;
    for r in written {
        let replica = &mut world.replicas[r];
        let model = replica.model().clone();
        if let Err(problem) = check(replica.db(), &model, id_count) {
            panic!("{}: {problem}", replica.device);
        }
        assert_eq!(replica.db().root().is_none(), model.records.is_empty(), "{}", replica.device);
    }
    for a in &world.replicas {
        for b in &world.replicas {
            let same_records = a.model().records == b.model().records;
            let same_root = a.db.as_ref().unwrap().root() == b.db.as_ref().unwrap().root();
            assert_eq!(
                same_root, same_records,
                "{} and {}: equal roots {same_root}, equal records {same_records}",
                a.device, b.device
            );
        }
    }
}

/// Runs one seed to the end and returns every disk's bytes.
fn run(seed: u64, trace: bool) -> Vec<Vec<u8>> {
    let mut rng = Rng(seed);
    // A few records make writes collide and IDs retire. Many records make the tree grow deep and
    // slots get reused.
    let id_count = [4, 30, 400][rng.below(3)];
    let replicas = DEVICES
        .into_iter()
        .map(|device| {
            let disk = Arc::new(Mutex::new(Disk::default()));
            let db = open(&disk, device).unwrap();
            Replica {
                device: device.into(),
                disk,
                db: Some(db),
                states: vec![(Model::default(), 0)],
            }
        })
        .collect();
    let mut world = World {
        rng,
        replicas,
        network: Vec::new(),
        syncing: Vec::new(),
        syncs_begun: 0,
        id_count,
        trace,
    };

    for step in 0..300 {
        let r = world.rng.below(world.replicas.len());
        let other = (r + 1 + world.rng.below(world.replicas.len() - 1)) % world.replicas.len();
        if world.rng.chance(8) {
            world.replicas[r].disk.lock().unwrap().fails_in = Some(world.rng.below(8) as u64);
        }
        let device = world.replicas[r].device.clone();
        let mut written = r;
        let what = match world.rng.below(100) {
            0..50 => {
                transact(&mut world, r);
                format!("{device} transacts")
            }
            50..62 => {
                merge_from(&mut world, r, other);
                format!("{device} merges from {}", world.replicas[other].device)
            }
            62..70 => {
                ask(&mut world, r, other);
                format!("{device} asks {} to sync", world.replicas[other].device)
            }
            70..90 => match deliver(&mut world) {
                Some(to) => {
                    written = to;
                    format!("a request or an answer reaches {}", world.replicas[to].device)
                }
                None => "nothing to deliver".into(),
            },
            90..95 => {
                recover(&mut world, r, None);
                format!("{device} loses power")
            }
            _ => {
                let replica = &mut world.replicas[r];
                match replica.db.take().expect("open").close() {
                    // Closing syncs, so from here a crash must lose nothing.
                    Ok(()) => replica.states = vec![(replica.model().clone(), 0)],
                    Err(Error::Io(_)) if replica.disk.lock().unwrap().failed => {}
                    Err(error) => panic!("{device} did not close: {error}"),
                }
                recover(&mut world, r, None);
                format!("{device} closes and reopens")
            }
        };
        if trace {
            let sizes: Vec<usize> = world
                .replicas
                .iter()
                .map(|replica| replica.disk.lock().unwrap().current.len())
                .collect();
            eprintln!("{step:3} {what}; disks hold {sizes:?} bytes");
        }
        check_world(&mut world, [written]);
    }

    // Quiet at the end. There are no more failures, every replica syncs with every other, and all
    // end up holding the same.
    for replica in &mut world.replicas {
        replica.disk.lock().unwrap().fails_in = None;
    }
    for _ in 0..2 {
        for r in 0..world.replicas.len() {
            for other in (0..world.replicas.len()).filter(|other| *other != r) {
                sync(&mut world, r, other);
            }
        }
    }
    check_world(&mut world, 0..3);
    for replica in &mut world.replicas {
        assert!(
            all_records(replica.db()).unwrap() == replica.model().records,
            "{}'s stamps differ from its model's",
            replica.device
        );
    }
    let roots: Vec<_> = world.replicas.iter().map(|replica| replica.db.as_ref().unwrap().root()).collect();
    assert!(roots.iter().all(|root| *root == roots[0]), "the replicas did not converge");
    // And the same again once closed and read back from the disks alone.
    for replica in &mut world.replicas {
        replica.db.take().expect("open").close().unwrap();
        replica.db = Some(open(&replica.disk, &replica.device).unwrap());
    }
    check_world(&mut world, 0..3);
    check_damage_is_noticed(&mut world);

    world
        .replicas
        .iter()
        .map(|replica| replica.disk.lock().unwrap().current.clone())
        .collect()
}

fn seeds() -> Vec<u64> {
    if let Ok(seed) = std::env::var("SIM_SEED") {
        return vec![seed.parse().expect("SIM_SEED must be a number")];
    }
    let count = std::env::var("SIM_SEEDS").map_or(100, |count| count.parse().expect("SIM_SEEDS must be a number"));
    (0..count).collect()
}

#[test]
fn every_seed_keeps_its_data_through_crashes_and_converges() {
    let trace = std::env::var("SIM_SEED").is_ok();
    for seed in seeds() {
        let outcome = std::panic::catch_unwind(|| run(seed, trace));
        if let Err(panic) = outcome {
            eprintln!("seed {seed} failed; replay it with SIM_SEED={seed}");
            std::panic::resume_unwind(panic);
        }
    }
}

#[test]
fn a_seed_runs_the_same_way_every_time() {
    for seed in [1, 2, 3] {
        assert!(run(seed, false) == run(seed, false), "seed {seed} gave two different runs");
    }
}
