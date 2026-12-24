// Native only. The npm package's tests run the same rules through the browser build.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::{Arc, Mutex};

use serde_json::json;
use starlingdb::file::{File, Storage};
use starlingdb::hash::hex;
use starlingdb::{Change, Changed, Db, Error, MIN_SYNC_BUDGET_BYTES, SYNC_BUDGET_BYTES, SyncReply, SyncRequest, SyncStep};

fn db(device: &str) -> Db {
    Db::in_memory(device).unwrap()
}

fn insert(db: &mut Db, id: &str, title: &str) {
    let mut tx = db.begin();
    tx.insert("todos", id, json!({ "title": title, "done": false })).unwrap();
    tx.commit().unwrap();
}

fn update(db: &mut Db, id: &str, values: serde_json::Value) {
    let mut tx = db.begin();
    tx.update("todos", id, values).unwrap();
    tx.commit().unwrap();
}

/// `count` records, enough for a tree several levels deep.
fn fill(db: &mut Db, count: usize) {
    let mut tx = db.begin();
    for i in 0..count {
        tx.insert("todos", &format!("t{i:05}"), json!({ "title": format!("Todo {i}"), "done": false }))
            .unwrap();
    }
    tx.commit().unwrap();
}

fn changed(ids: &[&str]) -> Vec<Changed> {
    let changed = |id: &&str| Changed {
        collection: "todos".into(),
        id: (*id).into(),
    };
    ids.iter().map(changed).collect()
}

/// One request as a test counts it.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Trip {
    /// Ranges asked about.
    ranges: usize,
    /// Records sent, and records received.
    sent: usize,
    received: usize,
}

/// The first request of every sync: whether the two copies are the same.
const ASK: Trip = Trip {
    ranges: 1,
    sent: 0,
    received: 0,
};

/// What a sync cost: one `Trip` for each request, and the size of the largest request or answer, as
/// JSON.
#[derive(Debug, Default)]
struct Cost {
    trips: Vec<Trip>,
    largest_bytes: usize,
}

impl Cost {
    fn sent(&self) -> usize {
        self.trips.iter().map(|trip| trip.sent).sum()
    }
    fn received(&self) -> usize {
        self.trips.iter().map(|trip| trip.received).sum()
    }
    fn ranges(&self) -> usize {
        self.trips.iter().map(|trip| trip.ranges).sum()
    }
}

/// What a whole sync did.
#[derive(Debug)]
struct Synced {
    /// Every record that `on_change` was told of, in key order.
    changed: Vec<Changed>,
    same: bool,
}

trait SyncAll {
    /// `Db::sync_within`, which also gathers what changed.
    fn sync_all(&mut self, budget_bytes: usize, exchange: impl FnMut(&SyncRequest) -> Result<SyncReply, Error>) -> Result<Synced, Error>;
}

impl SyncAll for Db {
    fn sync_all(&mut self, budget_bytes: usize, exchange: impl FnMut(&SyncRequest) -> Result<SyncReply, Error>) -> Result<Synced, Error> {
        let mut changed = Vec::new();
        let same = self.sync_within(budget_bytes, exchange, |arrived| {
            assert!(!arrived.is_empty());
            changed.extend(arrived);
        })?;
        changed.sort_unstable();
        changed.dedup(); // One record can change twice.
        Ok(Synced { changed, same })
    }
}

/// Syncs `device` with `server` within `budget_bytes`, and checks that every request and answer fits
/// in it. Returns what the device was told changed, and what the sync cost.
fn sync_within(device: &mut Db, server: &mut Db, budget_bytes: usize) -> (Vec<Changed>, Cost) {
    let mut cost = Cost::default();
    let changed = device
        .sync_all(budget_bytes, |request| {
            let request_bytes = request.to_json().to_string().len();
            let reply = server.answer_sync_within(request, budget_bytes)?;
            let reply_bytes = reply.to_json().to_string().len();
            assert!(request_bytes <= budget_bytes, "a request of {request_bytes} bytes");
            assert!(reply_bytes <= budget_bytes, "an answer of {reply_bytes} bytes");
            cost.largest_bytes = cost.largest_bytes.max(request_bytes).max(reply_bytes);
            cost.trips.push(Trip {
                ranges: request.ranges.len(),
                sent: request.changes.len(),
                received: reply.changes.len(),
            });
            Ok(reply)
        })
        .unwrap()
        .changed;
    (changed, cost)
}

fn sync(device: &mut Db, server: &mut Db) -> (Vec<Changed>, Cost) {
    sync_within(device, server, SYNC_BUDGET_BYTES)
}

#[test]
fn two_devices_sync_through_a_servers_copy() {
    let (mut server, mut laptop, mut phone) = (db("server"), db("laptop"), db("phone"));
    insert(&mut laptop, "a", "Buy milk");
    insert(&mut phone, "b", "Call home");

    // The server holds nothing. The laptop learns this, and sends its one record.
    let (arrived, cost) = sync(&mut laptop, &mut server);
    assert_eq!(arrived, changed(&[]));
    assert_eq!(
        cost.trips,
        [
            ASK,
            Trip {
                ranges: 0,
                sent: 1,
                received: 0
            }
        ]
    );
    assert_eq!(sync(&mut phone, &mut server).0, changed(&["a"]));
    assert_eq!(sync(&mut laptop, &mut server).0, changed(&["b"]));
    assert_eq!(laptop.root(), server.root());
    assert_eq!(phone.root(), server.root());

    // With nothing new on either side, one request settles it and nothing travels.
    assert_eq!(sync(&mut phone, &mut server).1.trips, [ASK]);

    // While apart, each device writes a different field of the record. Each field goes to the other
    // device.
    update(&mut laptop, "a", json!({ "title": "Buy oat milk" }));
    update(&mut phone, "a", json!({ "done": true }));
    assert_eq!(sync(&mut laptop, &mut server).0, changed(&[]));
    assert_eq!(sync(&mut phone, &mut server).0, changed(&["a"]));
    assert_eq!(sync(&mut laptop, &mut server).0, changed(&["a"]));
    let merged = json!({ "title": "Buy oat milk", "done": true });
    assert_eq!(laptop.begin().get("todos", "a").unwrap(), merged.as_object().cloned());
    assert_eq!(phone.begin().get("todos", "a").unwrap(), merged.as_object().cloned());
    assert_eq!(laptop.root(), phone.root());
}

#[test]
fn a_sync_costs_by_what_differs_not_by_what_is_held() {
    const RECORDS: usize = 20_000;
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, RECORDS);
    // The server holds nothing, so the laptop sends every record, a budget's worth at a time.
    let (_, cost) = sync(&mut laptop, &mut server);
    assert_eq!((cost.sent(), cost.received()), (RECORDS, 0));
    assert!(cost.trips.len() > 3, "{} requests", cost.trips.len());
    assert_eq!(laptop.root(), server.root());

    // One record changed on each side. Only the ranges that hold those two records are asked about. Each record's changed field travels one way, to the copy that lacks it.
    update(&mut laptop, "t00042", json!({ "done": true }));
    update(&mut server, "t04200", json!({ "done": true }));
    let (arrived, cost) = sync(&mut laptop, &mut server);
    assert_eq!(arrived, changed(&["t04200"]));
    assert_eq!((cost.sent(), cost.received()), (1, 1));
    assert!(cost.ranges() <= 12, "{} ranges", cost.ranges());
    assert!(cost.trips.len() <= 6, "{} requests", cost.trips.len());
    assert!(cost.largest_bytes < 16 * 1024, "{} bytes", cost.largest_bytes);
    assert_eq!(laptop.root(), server.root());

    // Only the server has something new, so nothing goes back.
    update(&mut server, "t00007", json!({ "done": true }));
    let (arrived, cost) = sync(&mut laptop, &mut server);
    assert_eq!(arrived, changed(&["t00007"]));
    assert_eq!((cost.sent(), cost.received()), (0, 1));
    assert_eq!(laptop.root(), server.root());

    // A new record only the laptop has is sent, and nothing comes back.
    insert(&mut laptop, "new", "Water plants");
    let (arrived, cost) = sync(&mut laptop, &mut server);
    assert_eq!(arrived, changed(&[]));
    assert_eq!((cost.sent(), cost.received()), (1, 0));
    assert_eq!(laptop.root(), server.root());
}

#[test]
fn a_record_both_copies_changed_sends_only_the_fields_each_copy_wins() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    let mut tx = laptop.begin();
    tx.insert(
        "todos",
        "a",
        json!({ "title": "Buy milk", "done": false, "notes": "x".repeat(1000) }),
    )
    .unwrap();
    tx.commit().unwrap();
    sync(&mut laptop, &mut server);
    update(&mut laptop, "a", json!({ "title": "Buy oat milk" }));
    update(&mut server, "a", json!({ "done": true }));

    let (mut sent, mut received) = (Vec::new(), Vec::new());
    let synced = laptop
        .sync_all(SYNC_BUDGET_BYTES, |request| {
            let reply = server.answer_sync(request)?;
            sent.extend(request.changes.iter().map(|change| change.record.clone()));
            received.extend(reply.changes.iter().map(|change| change.record.clone()));
            Ok(reply)
        })
        .unwrap();
    assert!(synced.same);
    // The notes, which neither changed, stay where they are.
    assert_eq!(sent, ["2.laptop\ntitle \"Buy oat milk\""]);
    assert_eq!(received, ["2.server\ndone true"]);
    assert_eq!(laptop.root(), server.root());
    let merged = laptop.begin().get("todos", "a").unwrap().unwrap();
    assert_eq!((&merged["title"], &merged["done"]), (&json!("Buy oat milk"), &json!(true)));
}

#[test]
fn a_field_both_copies_changed_travels_one_way_unless_its_stamps_are_the_same() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 100);
    sync(&mut laptop, &mut server);
    // The laptop wrote `t00001` twice and the server once, and the other way round for `t00002`.
    update(&mut laptop, "t00001", json!({ "done": true }));
    update(&mut laptop, "t00001", json!({ "title": "twice" }));
    update(&mut server, "t00001", json!({ "title": "once" }));
    update(&mut server, "t00002", json!({ "done": true }));
    update(&mut server, "t00002", json!({ "title": "twice" }));
    update(&mut laptop, "t00002", json!({ "title": "once" }));
    let (arrived, cost) = sync(&mut laptop, &mut server);
    assert_eq!(arrived, changed(&["t00002"]));
    assert_eq!((cost.sent(), cost.received()), (1, 1));
    assert_eq!(laptop.root(), server.root());

    // Two copies that share a device name can write different values at one stamp. The stamps do
    // not say which wins, so the other record comes here, and the greater value is kept. If that is
    // the other's, the copies are then the same, and nothing need go back.
    let mut twin = Db::from_bytes(laptop.to_bytes().unwrap(), "laptop").unwrap();
    update(&mut laptop, "t00003", json!({ "title": "here" }));
    update(&mut twin, "t00003", json!({ "title": "there" }));
    let (arrived, cost) = sync(&mut laptop, &mut twin);
    assert_eq!(arrived, changed(&["t00003"]));
    assert_eq!((cost.sent(), cost.received()), (0, 1));
    assert_eq!(laptop.root(), twin.root());
    assert_eq!(laptop.begin().get("todos", "t00003").unwrap().unwrap()["title"], json!("there"));
    update(&mut laptop, "t00006", json!({ "title": "zebra" }));
    update(&mut twin, "t00006", json!({ "title": "aardvark" }));
    let (arrived, cost) = sync(&mut laptop, &mut twin);
    assert_eq!(arrived, changed(&[]));
    assert_eq!((cost.sent(), cost.received()), (1, 1));
    assert_eq!(laptop.root(), twin.root());
    assert_eq!(twin.begin().get("todos", "t00006").unwrap().unwrap()["title"], json!("zebra"));

    // One field is tied at one stamp, beside a field that one copy wins. The stamps settle the
    // second field. Then the same sync compares again and settles the first.
    update(&mut laptop, "t00008", json!({ "title": "here" }));
    update(&mut twin, "t00008", json!({ "title": "there" }));
    update(&mut twin, "t00008", json!({ "done": true }));
    assert_eq!(sync(&mut laptop, &mut twin).0, changed(&["t00008"]));
    assert_eq!(laptop.root(), twin.root());
    let merged = laptop.begin().get("todos", "t00008").unwrap().unwrap();
    assert_eq!((&merged["title"], &merged["done"]), (&json!("there"), &json!(true)));

    // A deletion wins from either side, whatever the other wrote since.
    let mut tx = laptop.begin();
    tx.delete("todos", "t00004").unwrap();
    tx.commit().unwrap();
    update(&mut twin, "t00004", json!({ "done": true }));
    let mut tx = twin.begin();
    tx.delete("todos", "t00005").unwrap();
    tx.commit().unwrap();
    update(&mut laptop, "t00005", json!({ "done": true }));
    let (arrived, cost) = sync(&mut laptop, &mut twin);
    assert_eq!(arrived, changed(&["t00005"]));
    assert_eq!((cost.sent(), cost.received()), (1, 1));
    assert_eq!(laptop.root(), twin.root());
}

#[test]
fn a_copy_with_no_records_takes_every_record_like_any_other() {
    let (mut server, mut phone) = (db("server"), db("phone"));
    fill(&mut server, 3000);
    let (arrived, cost) = sync_within(&mut phone, &mut server, MIN_SYNC_BUDGET_BYTES);
    assert_eq!(arrived.len(), 3000);
    assert_eq!((cost.sent(), cost.received()), (0, 3000));
    assert!(cost.trips.len() > 5, "{} requests", cost.trips.len());
    assert_eq!(phone.root(), server.root());

    // A first download that stops halfway leaves what arrived, and the next sync takes the rest.
    let (mut tablet, mut requests) = (db("tablet"), 0);
    let mut told = Vec::new();
    let stopped = tablet.sync_within(
        MIN_SYNC_BUDGET_BYTES,
        |request| {
            requests += 1;
            if requests > cost.trips.len() / 2 {
                return Err(Error::Invalid("offline".into()));
            }
            server.answer_sync_within(request, MIN_SYNC_BUDGET_BYTES)
        },
        |arrived| told.push(arrived.len()),
    );
    assert!(stopped.is_err());
    // It told of every record that arrived, one answer's worth at a time.
    assert_eq!(
        told.iter().sum::<usize>(),
        tablet.begin().count("todos", &Default::default()).unwrap()
    );
    assert!(told.len() > 1);
    let (_, rest) = sync_within(&mut tablet, &mut server, MIN_SYNC_BUDGET_BYTES);
    assert!((500..2500).contains(&rest.received()), "{} records", rest.received());
    assert_eq!(tablet.root(), server.root());
}

#[test]
fn an_upload_of_more_records_than_one_comparison_lists_is_still_one_sync() {
    // Far more keys than one comparison lists at this budget, so it takes more comparisons than a sync
    // allows to get nowhere.
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 20_000);
    insert(&mut server, "z", "Already there");
    let mut requests = 0;
    let synced = laptop
        .sync_all(MIN_SYNC_BUDGET_BYTES, |request| {
            requests += 1;
            // Some other device writes to the server throughout, but for the end.
            if requests < 60 && requests % 5 == 0 {
                insert(&mut server, &format!("t0{requests}"), "Written meanwhile");
            }
            server.answer_sync_within(request, MIN_SYNC_BUDGET_BYTES)
        })
        .unwrap();
    assert!(requests > 60, "{requests} requests");
    assert!(synced.same);
    assert_eq!(laptop.root(), server.root());
}

#[test]
fn a_server_that_loses_what_it_is_sent_does_not_keep_a_sync_going_forever() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 20_000);
    insert(&mut server, "z", "Already there");
    let mut requests = 0;
    let synced = laptop
        .sync_all(MIN_SYNC_BUDGET_BYTES, |request| {
            requests += 1;
            assert!(requests < 1000, "the sync does not end");
            let mut request = request.clone();
            request.changes.clear();
            server.answer_sync_within(&request, MIN_SYNC_BUDGET_BYTES)
        })
        .unwrap();
    assert!(!synced.same);
}

#[test]
fn every_request_and_answer_fits_the_budget() {
    // Many differences on both sides, synced with the smallest budget. This takes many requests,
    // and none is too large.
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 6000);
    sync(&mut laptop, &mut server);
    for i in (0..6000).step_by(7) {
        update(&mut laptop, &format!("t{i:05}"), json!({ "done": true }));
    }
    for i in (0..6000).step_by(11) {
        update(&mut server, &format!("t{i:05}"), json!({ "title": "Changed" }));
    }
    for i in 0..600 {
        insert(&mut server, &format!("s{i:03}"), "From the server");
        insert(&mut laptop, &format!("l{i:03}"), "From the laptop");
    }
    // `sync_within` checks each request and answer against the budget.
    let (_, cost) = sync_within(&mut laptop, &mut server, MIN_SYNC_BUDGET_BYTES);
    assert!(cost.trips.len() > 10, "{} requests", cost.trips.len());
    assert_eq!(laptop.root(), server.root());
}

#[test]
fn syncing_ends_where_merging_both_ways_does() {
    // Pairs of copies written to at random. Syncing them must leave both where
    // merging every record of each into the other would.
    let mut seed: u64 = 7;
    let mut random = |below: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % below
    };
    for round in 0..30 {
        let (mut a, mut b) = (db("a"), db("b"));
        for db in [&mut a, &mut b] {
            let mut tx = db.begin();
            for _ in 0..random(400) {
                let id = format!("r{}", random(300));
                let title = format!("Title {}", random(1000));
                match random(3) {
                    0 => _ = tx.insert("todos", &id, json!({ "title": title })),
                    1 => _ = tx.update("todos", &id, json!({ "title": title })),
                    _ => _ = tx.delete("todos", &id),
                }
            }
            tx.commit().unwrap();
        }
        let (mut a_merged, mut b_merged) = (
            Db::from_bytes(a.to_bytes().unwrap(), "a").unwrap(),
            Db::from_bytes(b.to_bytes().unwrap(), "b").unwrap(),
        );
        a_merged.merge(&b_merged.changes().unwrap()).unwrap();
        b_merged.merge(&a_merged.changes().unwrap()).unwrap();
        sync_within(&mut a, &mut b, MIN_SYNC_BUDGET_BYTES);
        assert_eq!(a.root(), a_merged.root(), "round {round}");
        assert_eq!(b.root(), b_merged.root(), "round {round}");
    }
}

#[test]
fn an_answer_that_never_arrives_costs_nothing_to_make_up_for() {
    let (mut server, mut laptop, mut phone) = (db("server"), db("laptop"), db("phone"));
    fill(&mut laptop, 2000);
    sync(&mut laptop, &mut server);
    sync(&mut phone, &mut server);

    insert(&mut laptop, "b", "Call home");
    sync(&mut laptop, &mut server);
    insert(&mut phone, "c", "Water plants");
    // Each of the phone's requests is answered, but the last answer is lost on its way.
    let mut answers = 0;
    let lost = phone.sync_all(SYNC_BUDGET_BYTES, |request| {
        let reply = server.answer_sync(request)?;
        answers += 1;
        if request.changes.is_empty() {
            Ok(reply)
        } else {
            Err(Error::Invalid("the answer was lost".into()))
        }
    });
    assert!(lost.is_err());
    assert!(answers > 1);

    // Nothing was remembered, so the next sync is like any other.
    let (arrived, cost) = sync(&mut phone, &mut server);
    assert_eq!(arrived, changed(&["b"]));
    assert!(cost.sent() <= 2 && cost.received() <= 2, "{cost:?}");
    assert_eq!(phone.root(), server.root());
}

#[test]
fn a_copy_never_seen_before_syncs_like_any_other() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 2000);
    sync(&mut laptop, &mut server);

    // A copy of the laptop's file, opened under a new name, with one change of its own.
    let mut copy = Db::from_bytes(laptop.to_bytes().unwrap(), "copy").unwrap();
    update(&mut copy, "t00100", json!({ "done": true }));
    let (arrived, cost) = sync(&mut copy, &mut server);
    assert_eq!(arrived, changed(&[]));
    // Only the field the copy changed travels. The server's older record is not fetched.
    assert_eq!((cost.sent(), cost.received()), (1, 0));
    assert_eq!(copy.root(), server.root());

    // A server restored from nothing is filled again by whichever copy syncs next.
    let mut server = db("server");
    assert_eq!(sync(&mut copy, &mut server).1.sent(), 2000);
    assert_eq!(copy.root(), server.root());
}

#[test]
fn a_record_written_on_the_asking_copy_during_a_sync_goes_with_this_sync_or_the_next() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 2000);
    sync(&mut laptop, &mut server);
    update(&mut server, "t01000", json!({ "done": true }));

    let mut syncer = laptop.start_sync().unwrap();
    let mut written = false;
    let same = loop {
        let reply = server.answer_sync(syncer.request()).unwrap();
        if !written {
            // Write between the steps of one sync. The sync keeps no hold on the laptop's file.
            written = true;
            update(&mut laptop, "t00001", json!({ "done": true }));
            insert(&mut laptop, "new", "Written meanwhile");
        }
        if let Some(same) = laptop.sync_step(&mut syncer, &reply).unwrap().same {
            break same;
        }
    };
    assert_eq!(same, laptop.root() == server.root());
    sync(&mut laptop, &mut server);
    assert_eq!(laptop.root(), server.root());
    assert_eq!(server.begin().get("todos", "new").unwrap().unwrap()["title"], "Written meanwhile");
}

#[test]
fn a_sync_run_step_by_step_lets_the_app_write_between_steps() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 2000);
    insert(&mut server, "b", "Call home");

    // As a caller whose answers come later runs it: the app writes while an answer is on its way.
    let mut syncer = laptop.start_sync().unwrap();
    let (mut steps, mut arrived) = (0, Vec::new());
    let same = loop {
        let reply = server.answer_sync(syncer.request()).unwrap();
        steps += 1;
        if steps == 2 {
            insert(&mut laptop, "c", "Written meanwhile");
        }
        let step = laptop.sync_step(&mut syncer, &reply).unwrap();
        arrived.extend(step.changed);
        if let Some(same) = step.same {
            break same;
        }
    };
    // The copies still differ after the first comparison, so the sync compares again, and the write
    // goes with it.
    assert_eq!((arrived, same), (changed(&["b"]), true));
    assert_eq!(laptop.root(), server.root());
    let reply = server.answer_sync(syncer.request()).unwrap();
    assert!(laptop.sync_step(&mut syncer, &reply).is_err(), "a sync that is over stays over");
}

#[test]
fn a_write_to_the_other_copy_during_a_sync_is_found_and_fetched() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 2000);
    sync(&mut laptop, &mut server);
    update(&mut laptop, "t00500", json!({ "done": true }));

    // Another device's record reaches the server between the laptop's requests. So the
    // server's root differs at the end. The sync compares again,
    // so one call still ends with the same records.
    let mut requests = 0;
    let synced = laptop
        .sync_all(SYNC_BUDGET_BYTES, |request| {
            requests += 1;
            if requests == 2 {
                insert(&mut server, "c", "Water plants");
            }
            server.answer_sync(request)
        })
        .unwrap();
    assert_eq!((synced.changed, synced.same), (changed(&["c"]), true));
    assert_eq!(laptop.root(), server.root());

    // It compares again only a limited number of times. A copy that is written to before each answer
    // never ends the same, and the sync reports this.
    let mut requests = 0;
    let synced = laptop
        .sync_all(SYNC_BUDGET_BYTES, |request| {
            requests += 1;
            insert(&mut server, &format!("late{requests}"), "Written meanwhile");
            server.answer_sync(request)
        })
        .unwrap();
    assert!(!synced.same, "{synced:?}");
    assert_ne!(laptop.root(), server.root());
    assert!(
        laptop
            .sync_all(SYNC_BUDGET_BYTES, |request| server.answer_sync(request))
            .unwrap()
            .same
    );
}

#[test]
fn an_answer_that_brings_nothing_asked_for_is_refused() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut server, 2000);
    sync(&mut laptop, &mut server);
    update(&mut server, "t00700", json!({ "done": true }));

    // Answer each kind of thing a request asks for with none of it. The sync ends in an error.
    // Otherwise it would ask the same again without end.
    let empty = |server: &mut Db, request: &SyncRequest, strip: fn(&mut SyncReply)| {
        let mut reply = server.answer_sync(request)?;
        strip(&mut reply);
        Ok(reply)
    };
    let no_ranges: fn(&mut SyncReply) = |reply| reply.ranges.clear();
    let refused = laptop
        .sync_all(SYNC_BUDGET_BYTES, |request| empty(&mut server, request, no_ranges))
        .unwrap_err();
    assert!(refused.to_string().contains("none of the ranges"), "{refused}");

    let no_records: fn(&mut SyncReply) = |reply| reply.changes.clear();
    let refused = laptop
        .sync_all(SYNC_BUDGET_BYTES, |request| empty(&mut server, request, no_records))
        .unwrap_err();
    assert!(refused.to_string().contains("none of the records"), "{refused}");

    // A root that keeps changing, and nothing that was asked for.
    let only_root: fn(&mut SyncReply) = |reply| {
        let mut other = db("other");
        insert(&mut other, "elsewhere", "Unrelated");
        reply.root = other.root();
        reply.ranges.clear();
        reply.changes.clear();
    };
    let mut requests = 0;
    let refused = laptop.sync_all(SYNC_BUDGET_BYTES, |request| {
        requests += 1;
        if requests == 1 {
            return server.answer_sync(request);
        }
        empty(&mut server, request, only_root)
    });
    assert!(refused.unwrap_err().to_string().contains("none of the ranges"));

    // Unhindered, the same sync ends.
    assert!(
        laptop
            .sync_all(SYNC_BUDGET_BYTES, |request| server.answer_sync(request))
            .unwrap()
            .same
    );
}

#[test]
fn answering_without_records_to_merge_changes_nothing() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut server, 500);
    insert(&mut laptop, "a", "Buy milk");
    let (root, file) = (server.root(), server.to_bytes().unwrap());
    let mut syncer = laptop.start_sync().unwrap();
    loop {
        let request = syncer.request().clone();
        let reply = server.answer_sync(&request).unwrap();
        if request.changes.is_empty() {
            assert_eq!(reply.root, root);
            assert_eq!(server.root(), root);
            assert!(server.to_bytes().unwrap() == file, "answering wrote to the file");
        }
        if laptop.sync_step(&mut syncer, &reply).unwrap().same.is_some() {
            break;
        }
    }
}

#[test]
fn a_record_too_large_for_the_budget_travels_alone() {
    // Each copy holds a record larger than the budget, among others that fit.
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    fill(&mut laptop, 50);
    fill(&mut server, 50);
    insert(&mut laptop, "big-here", &"x".repeat(MIN_SYNC_BUDGET_BYTES));
    insert(&mut server, "big-there", &"y".repeat(MIN_SYNC_BUDGET_BYTES));
    insert(&mut laptop, "small-here", "From the laptop");
    insert(&mut server, "small-there", "From the server");

    // A message over the budget holds one record and nothing else, but for where a list of records
    // stopped.
    let alone = |ranges: usize, want: usize, changes: usize| ranges <= 1 && (want, changes) == (0, 1);
    let mut over = 0;
    let mut within = |request: &SyncRequest, server: &mut Db| {
        let reply = server.answer_sync_within(request, MIN_SYNC_BUDGET_BYTES)?;
        if request.to_json().to_string().len() > MIN_SYNC_BUDGET_BYTES {
            assert!(
                request.ranges.is_empty() && alone(0, request.want.len(), request.changes.len()),
                "{request:?}"
            );
            over += 1;
        }
        if reply.to_json().to_string().len() > MIN_SYNC_BUDGET_BYTES {
            assert!(alone(reply.ranges.len(), 0, reply.changes.len()), "{reply:?}");
            over += 1;
        }
        Ok(reply)
    };
    laptop
        .sync_all(MIN_SYNC_BUDGET_BYTES, |request| within(request, &mut server))
        .unwrap();
    assert_eq!(laptop.root(), server.root());

    // A copy with no records takes both large records, and a copy with no records is sent both.
    let (mut phone, mut backup) = (db("phone"), db("backup"));
    phone
        .sync_all(MIN_SYNC_BUDGET_BYTES, |request| within(request, &mut server))
        .unwrap();
    assert_eq!(phone.root(), server.root());
    phone
        .sync_all(MIN_SYNC_BUDGET_BYTES, |request| within(request, &mut backup))
        .unwrap();
    assert_eq!(backup.root(), phone.root());
    // One each way between the laptop and the server, two to the phone, and two to the backup.
    assert_eq!(over, 6);

    assert!(laptop.start_sync_within(MIN_SYNC_BUDGET_BYTES - 1).is_err());
}

#[test]
fn requests_and_replies_travel_as_json() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    insert(&mut laptop, "a", "Buy milk");
    insert(&mut server, "b", "Call home");

    // It asks about everything, from the start to no end.
    let mut syncer = laptop.start_sync().unwrap();
    let request = syncer.request().clone();
    let sent = request.to_json();
    let laptop_root = hex(&laptop.root().unwrap());
    assert_eq!(sent, json!({ "v": 2, "ranges": [["", null, laptop_root]] }));
    assert_eq!(
        SyncRequest::from_json(&serde_json::from_str(&sent.to_string()).unwrap()).unwrap(),
        request
    );

    // The roots differ, and the server holds few records, so it lists them: each one's name, its
    // outline and the start of its hash.
    let reply = server.answer_sync(&request).unwrap();
    let answered = reply.to_json();
    let server_root = hex(&server.root().unwrap());
    let version = answered["ranges"][0]["records"][0][2].as_str().unwrap();
    assert_eq!(version.len(), 16);
    let listed = json!([["todos/b", "1.server\ndone\ntitle", version]]);
    assert_eq!(answered, json!({ "root": server_root, "ranges": [{ "records": listed }] }));
    assert_eq!(SyncReply::from_json(&answered).unwrap(), reply);

    // The laptop now knows which records differ. It sends `a` and asks for `b`.
    assert_eq!(
        laptop.sync_step(&mut syncer, &reply).unwrap(),
        SyncStep {
            changed: vec![],
            same: None
        }
    );
    let sent = syncer.request().to_json();
    assert_eq!(
        sent,
        json!({
            "v": 2,
            "want": [["todos/b"]],
            "changes": [{ "collection": "todos", "id": "a", "record": "1.laptop\ndone false\ntitle \"Buy milk\"" }],
        })
    );
    assert_eq!(&SyncRequest::from_json(&sent).unwrap(), syncer.request());
    let reply = server.answer_sync(syncer.request()).unwrap();
    assert_eq!(
        reply.to_json(),
        json!({
            "root": hex(&server.root().unwrap()),
            "changes": [{ "collection": "todos", "id": "b", "record": "1.server\ndone false\ntitle \"Call home\"" }],
        })
    );
    assert_eq!(
        laptop.sync_step(&mut syncer, &reply).unwrap(),
        SyncStep {
            changed: changed(&["b"]),
            same: Some(true)
        }
    );

    // An empty copy has no root. An empty copy's answer says it has none.
    let mut empty = db("empty");
    let request = empty.start_sync().unwrap().request().clone();
    assert_eq!(request.to_json(), json!({ "v": 2, "ranges": [["", null, null]] }));
    // So the records come at once.
    let whole = server.answer_sync(&request).unwrap();
    assert_eq!(
        (whole.to_json()["ranges"].clone(), whole.changes.len()),
        (json!([{ "records": [] }]), 2)
    );
    let same = empty.answer_sync(&request).unwrap();
    assert_eq!(same.to_json(), json!({ "root": null, "ranges": [null] }));
    assert_eq!(SyncReply::from_json(&same.to_json()).unwrap(), same);
    // A request may ask for nothing.
    assert_eq!(SyncRequest::from_json(&json!({ "v": 2 })).unwrap(), SyncRequest::default());

    // Many records are answered in parts.
    fill(&mut server, 1000);
    let reply = server.answer_sync(&laptop.start_sync().unwrap().request().clone()).unwrap();
    let answered = reply.to_json();
    let part = &answered["ranges"][0];
    let (cuts, roots) = (part["cuts"].as_array().unwrap(), part["roots"].as_array().unwrap());
    assert!(cuts.len() > 5 && roots.len() == cuts.len() + 1, "{part}");
    assert!(cuts.iter().all(|cut| cut.as_str().unwrap().starts_with("todos/")), "{part}");
    assert_eq!(SyncReply::from_json(&answered).unwrap(), reply);

    // A request of another version is refused, and the error says which side to update. A request
    // must say its version.
    for (version, behind) in [(3, "copy that answers"), (1, "copy that asks")] {
        let refused = SyncRequest::from_json(&json!({ "v": version })).unwrap_err();
        assert_eq!(refused.code(), "version");
        assert!(refused.to_string().contains(behind), "{refused}");
    }
    let unversioned = SyncRequest::from_json(&json!({ "ranges": [] })).unwrap_err();
    assert_eq!(unversioned.code(), "invalid");

    for (bad, problem) in [
        (json!([]), "an object"),
        (json!({ "v": 2, "ranges": "abc" }), "`ranges`"),
        (json!({ "v": 2, "ranges": [["", null]] }), "`ranges`"),
        (json!({ "v": 2, "ranges": [["", null, "abc"]] }), "`ranges`"),
        (
            json!({ "v": 2, "ranges": [["", null, "ABCDEF0123456789ABCDEF0123456789"]] }),
            "`ranges`",
        ),
        (json!({ "v": 2, "ranges": [["", 7, null]] }), "`ranges`"),
        (json!({ "v": 2, "want": "todos/a" }), "`want`"),
        (json!({ "v": 2, "want": ["todos/a"] }), "`want`"),
        (json!({ "v": 2, "want": [["todos/a", "title"]] }), "`want`"),
        (json!({ "v": 2, "changes": 7 }), "`changes`"),
        (
            json!({ "v": 2, "changes": [{ "collection": "todos", "id": "a" }] }),
            "string `record`",
        ),
    ] {
        let refused = SyncRequest::from_json(&bad).unwrap_err().to_string();
        assert!(refused.contains(problem), "{bad}: {refused}");
    }
    for bad in [
        json!({ "root": "abc" }),
        json!({ "root": 7 }),
        json!({ "root": null, "ranges": "abc" }),
        json!({ "root": null, "ranges": [{}] }),
        json!({ "root": null, "ranges": [{ "cuts": ["a"], "roots": [null] }] }),
        json!({ "root": null, "ranges": [{ "records": [["todos/a", "live"]] }] }),
        json!(null),
        // Text that is not an answer at all, such as the body of a server's error. It must not be
        // read as a copy with no records.
        json!({}),
        json!({ "error": "unauthorized" }),
    ] {
        assert!(SyncReply::from_json(&bad).is_err(), "{bad}");
    }
    assert!(Change::from_json(&json!("a")).is_err());
    // A record is carried unread. It is refused when it is merged in, if it is not in its one
    // spelling.
    let misspelt = json!({ "v": 2, "changes": [{ "collection": "todos", "id": "a", "record": "1.laptop\ntitle  1" }] });
    let refused = server.answer_sync(&SyncRequest::from_json(&misspelt).unwrap()).unwrap_err();
    assert!(refused.to_string().contains("canonical"), "{refused}");
    // A budget too small to hold a record is refused, and so is a key that names no record, and a
    // range that ends before it starts.
    assert!(
        server
            .answer_sync_within(&SyncRequest::default(), MIN_SYNC_BUDGET_BYTES - 1)
            .is_err()
    );
    for bad in [
        json!({ "v": 2, "want": [["no slash"]] }),
        json!({ "v": 2, "ranges": [["b", "a", null]] }),
    ] {
        let refused = server.answer_sync(&SyncRequest::from_json(&bad).unwrap()).unwrap_err();
        assert!(matches!(refused, Error::Invalid(_)), "{bad}: {refused}");
    }
}

#[test]
fn a_reply_that_does_not_fit_what_was_asked_is_refused() {
    let mut laptop = db("laptop");
    insert(&mut laptop, "m", "Buy milk");
    let other = "0".repeat(32);
    let listed = |name: &str| json!([name, "1.server\ntitle", "0".repeat(16)]);
    for bad in [
        // Not cut at all, so asking about the parts would be asking the same again without end.
        json!([{ "cuts": [], "roots": [other] }]),
        json!([{ "cuts": [""], "roots": [null, other] }]),
        // Cut in no order.
        json!([{ "cuts": ["todos/b", "todos/a"], "roots": [other, other, other] }]),
        json!([{ "cuts": ["todos/b", "todos/b"], "roots": [other, other, other] }]),
        // Lists that are in no order, that go on past where they stop, and that stop where they start.
        json!([{ "records": [listed("todos/b"), listed("todos/a")] }]),
        json!([{ "records": [listed("todos/a"), listed("todos/a")] }]),
        json!([{ "records": [listed("todos/b")], "next": "todos/b" }]),
        json!([{ "records": [], "next": "" }]),
        // Not a record's name, and not an outline.
        json!([{ "records": [listed("todos")] }]),
        json!([{ "records": [["todos/m", "junk", "0".repeat(16)]] }]),
        // More than was asked about.
        json!([{ "records": [] }, { "records": [] }]),
    ] {
        let mut syncer = laptop.start_sync().unwrap();
        let reply = SyncReply::from_json(&json!({ "root": other, "ranges": bad })).unwrap();
        let refused = laptop.sync_step(&mut syncer, &reply).unwrap_err();
        assert!(matches!(refused, Error::Invalid(_)), "{bad}: {refused}");
        // The sync is over.
        assert!(laptop.sync_step(&mut syncer, &reply).unwrap_err().to_string().contains("over"));
    }
}

#[test]
fn records_of_any_name_and_size_sync() {
    // Names that sort differently as text than collection by collection, that hold a zero byte, and
    // that are as long as they may be. Records of one entry in the file, and of many.
    let collections = ["a", "a.b", "a\0", "a\0b", "é", &"c".repeat(200)];
    let ids = ["1", "1\0", "1\0\u{1}", "10", "2", "\0", "é", "\u{10ffff}", &"i".repeat(200)];
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    let mut size = 0;
    for db in [&mut server, &mut laptop] {
        let mut tx = db.begin();
        for collection in collections {
            for id in ids {
                size = (size + 377) % 3000;
                tx.insert(collection, id, json!({ "text": "x".repeat(size) })).unwrap();
            }
        }
        tx.commit().unwrap();
        fill(db, 500);
        db.verify().unwrap();
    }
    sync_within(&mut laptop, &mut server, MIN_SYNC_BUDGET_BYTES);
    assert_eq!(laptop.root(), server.root());
    laptop.verify().unwrap();
    server.verify().unwrap();
    let mut names = collections.to_vec();
    names.push("todos");
    names.sort_unstable();
    assert_eq!(laptop.begin().collections().unwrap(), names);
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    for collection in collections {
        let found = laptop.begin().query(collection, &Default::default()).unwrap();
        assert_eq!(
            found.iter().map(|found| found.id.as_str()).collect::<Vec<_>>(),
            sorted,
            "{collection}"
        );
    }
    let mut tx = laptop.begin();
    assert!(matches!(tx.insert("todos", &"i".repeat(201), json!({})), Err(Error::Invalid(_))));
}

#[test]
fn a_list_too_long_for_one_answer_goes_on_in_the_next() {
    // Few enough records to be listed, with more names of fields than one answer holds.
    let mut server = db("server");
    let mut tx = server.begin();
    for i in 0..60 {
        let fields = (0..100).map(|field| (format!("a-field-with-a-long-name-{field}"), json!(1)));
        tx.insert("todos", &format!("t{i:02}"), fields.collect::<serde_json::Map<_, _>>().into())
            .unwrap();
    }
    tx.commit().unwrap();
    let mut laptop = Db::from_bytes(server.to_bytes().unwrap(), "laptop").unwrap();
    for i in 0..60 {
        update(&mut server, &format!("t{i:02}"), json!({ "done": true }));
    }
    let (mut comparisons, mut stopped) = (0, 0);
    let exchange = |request: &SyncRequest| {
        comparisons += usize::from(request.ranges.iter().any(|range| range.from.is_empty() && range.to.is_none()));
        let reply = server.answer_sync_within(request, MIN_SYNC_BUDGET_BYTES)?;
        stopped += reply.to_json().to_string().matches("\"next\":").count();
        Ok(reply)
    };
    let synced = laptop.sync_all(MIN_SYNC_BUDGET_BYTES, exchange).unwrap();
    assert_eq!((synced.changed.len(), synced.same), (60, true));
    assert!(stopped > 2, "the lists stopped {stopped} times");
    // It found every record without starting over.
    assert_eq!(comparisons, 1);
}

#[test]
fn a_request_that_brings_what_is_not_a_record_is_at_fault_and_changes_nothing() {
    let mut server = db("server");
    insert(&mut server, "a", "Buy milk");
    let root = server.root();
    // A record that is not one, after a good one. Neither is merged.
    let good = db_with("laptop", "b").changes().unwrap().remove(0);
    let request = SyncRequest {
        changes: vec![
            good,
            Change {
                collection: "todos".into(),
                id: "c".into(),
                record: "nonsense".into(),
            },
        ],
        ..SyncRequest::default()
    };
    let refused = server.answer_sync(&request).unwrap_err();
    assert!(matches!(refused, Error::Invalid(_)), "{refused}");
    assert!(refused.to_string().contains("todos/c"), "{refused}");
    assert_eq!(server.root(), root);
}

fn db_with(device: &str, id: &str) -> Db {
    let mut db = db(device);
    insert(&mut db, id, "Call home");
    db
}

/// A disk that loses power. `cut_power` puts back the bytes as they were when last synced.
#[derive(Clone)]
struct Disk(Arc<Mutex<DiskFile>>);

struct DiskFile {
    current: File,
    synced: Vec<u8>,
}

impl Disk {
    fn new() -> Disk {
        Disk(Arc::new(Mutex::new(DiskFile {
            current: File::in_memory(),
            synced: Vec::new(),
        })))
    }

    fn open(&self, device: &str) -> Db {
        Db::open_file(File::from_storage(Box::new(self.clone()), device), device).unwrap()
    }

    /// Loses what was not synced, and opens the database again. `db` runs no destructor, as in a
    /// real power cut.
    fn cut_power(&self, db: Db, device: &str) -> Db {
        std::mem::forget(db);
        {
            let mut disk = self.0.lock().unwrap();
            disk.current = File::from_bytes(disk.synced.clone());
        }
        self.open(device)
    }
}

impl Storage for Disk {
    fn len_bytes(&self) -> starlingdb::Result<u64> {
        self.0.lock().unwrap().current.len_bytes()
    }

    fn read_at(&self, buffer: &mut [u8], offset_bytes: u64) -> starlingdb::Result<usize> {
        self.0.lock().unwrap().current.read_at(buffer, offset_bytes)
    }

    fn write_all_at(&self, bytes: &[u8], offset_bytes: u64) -> starlingdb::Result<()> {
        self.0.lock().unwrap().current.write_all_at(bytes, offset_bytes)
    }

    fn set_len(&self, length_bytes: u64) -> starlingdb::Result<()> {
        self.0.lock().unwrap().current.set_len(length_bytes)
    }

    fn sync(&self) -> starlingdb::Result<()> {
        let mut disk = self.0.lock().unwrap();
        let mut bytes = vec![0; disk.current.len_bytes()? as usize];
        disk.current.read_at(&mut bytes, 0)?;
        disk.synced = bytes;
        Ok(())
    }
}

#[test]
fn an_edit_after_a_power_cut_wins_over_the_one_synced_before_it() {
    let disk = Disk::new();
    let mut phone = disk.open("phone");
    let mut server = db("server");
    insert(&mut phone, "a", "original");
    update(&mut phone, "a", json!({ "title": "z, typed first" }));
    phone.sync(|request| server.answer_sync(request), |_| {}).unwrap();

    // If the power cut took back the first edit, the second would get the same stamp. The merge would
    // then keep whichever text is greater, so the first edit's text is the greater one.
    let mut phone = disk.cut_power(phone, "phone");
    update(&mut phone, "a", json!({ "title": "a, typed last" }));
    assert!(phone.sync(|request| server.answer_sync(request), |_| {}).unwrap());

    for db in [&mut phone, &mut server] {
        let title = db.begin().get("todos", "a").unwrap().unwrap()["title"].clone();
        assert_eq!(title, "a, typed last", "on {}", db.device());
    }
}
