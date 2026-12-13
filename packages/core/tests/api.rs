// Tests `api`, the JSON API that every language's binding exposes, as a binding would call it.
// Native only. tests/web.rs runs the JavaScript binding in a browser.
#![cfg(not(target_arch = "wasm32"))]

use serde_json::{Value as Json, json};
use starlingdb::Error;
use starlingdb::api::{Database, Operations, record_diff, record_fields, record_text};

fn open(device: &str) -> Database {
    Database::in_memory(device).unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T, Error>) -> &'static str {
    result.unwrap_err().code()
}

fn parsed(text: &str) -> Json {
    serde_json::from_str(text).unwrap()
}

#[test]
fn reads_and_writes_cross_as_json() {
    let db = open("a");
    db.insert("todos", "t1", &json!({ "title": "Buy milk", "done": false })).unwrap();
    db.insert("todos", "t2", &json!({ "title": "Ship", "done": true })).unwrap();
    db.update("todos", "t1", &json!({ "done": true })).unwrap();

    assert_eq!(
        db.get("todos", "t1").unwrap().as_deref().map(parsed),
        Some(json!({ "title": "Buy milk", "done": true }))
    );
    assert_eq!(db.get("todos", "none").unwrap(), None);
    assert_eq!(
        db.state("todos", "t2").unwrap(),
        json!({ "kind": "live", "values": { "title": "Ship", "done": true } })
    );
    assert_eq!(
        parsed(
            &db.query("todos", Some(&json!({ "where": { "title": { "startsWith": "S" } } })))
                .unwrap()
        ),
        json!([{ "id": "t2", "values": { "title": "Ship", "done": true } }])
    );
    assert_eq!(parsed(&db.query("todos", None).unwrap()).as_array().unwrap().len(), 2);
    assert_eq!(
        db.count("todos", Some(&json!({ "where": { "done": true }, "limit": 1 }))).unwrap(),
        2
    );
    assert_eq!(db.count_by("todos", "done", None).unwrap().values().sum::<usize>(), 2);
    assert_eq!(
        db.stamps("todos", "t2").unwrap().unwrap()["title"],
        json!({ "counter": 1, "device": "a" })
    );
    assert_eq!(db.collections().unwrap(), ["todos"]);

    db.delete("todos", "t2").unwrap();
    assert_eq!(db.state("todos", "t2").unwrap(), json!({ "kind": "deleted" }));
    assert_eq!(db.state("todos", "t3").unwrap(), json!({ "kind": "absent" }));
    assert_eq!(db.deleted_ids("todos", None).unwrap(), ["t2"]);
    assert_eq!(db.deleted_count("todos").unwrap(), 1);
    assert_eq!(db.root().unwrap().unwrap().len(), 32);
}

#[test]
fn every_error_has_a_code() {
    let db = open("a");
    db.insert("todos", "t1", &json!({ "title": "Buy milk" })).unwrap();
    assert_eq!(code(db.insert("todos", "t1", &json!({}))), "exists");
    assert_eq!(code(db.update("todos", "none", &json!({}))), "not-found");
    assert_eq!(code(db.delete("todos", "none")), "not-found");
    db.delete("todos", "t1").unwrap();
    db.delete("todos", "t1").unwrap(); // deleting again changes nothing
    assert_eq!(code(db.insert("todos", "t1", &json!({}))), "deleted");
    assert_eq!(code(db.update("todos", "t1", &json!({}))), "deleted");
    assert_eq!(code(db.answer_sync(&json!({ "v": 2 }))), "version");
    assert_eq!(code(db.answer_sync(&json!({ "v": "1" }))), "invalid");
    db.answer_sync(&json!({ "v": 1 })).unwrap();
    assert_eq!(code(db.answer_sync(&json!({}))), "invalid");
    assert_eq!(code(db.insert("todos", "t2", &json!("not an object"))), "invalid");
    assert_eq!(code(db.query("todos", Some(&json!({ "limit": 0 })))), "invalid");
    assert_eq!(code(db.count_by("todos", "title", Some(&json!({ "limit": 1 })))), "invalid");
    assert_eq!(code(db.merge(&json!([{ "collection": "todos" }]))), "invalid");
    assert_eq!(code(Database::from_bytes(b"not a database".to_vec(), "a")), "damaged");

    let path = std::env::temp_dir().join(format!("starlingdb-api-{}.starling", std::process::id()));
    let first = Database::open(&path, "a").unwrap();
    assert_eq!(code(Database::open(&path, "b")), "busy");
    first.close().unwrap();
    Database::open(&path, "b").unwrap().close().unwrap();
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_transaction_commits_all_or_nothing() {
    let db = open("a");
    let count = db
        .transaction(|tx| {
            tx.insert("todos", "t1", &json!({ "n": 1 }))?;
            tx.insert("todos", "t2", &json!({ "n": 2 }))?;
            // The database itself is refused while the function runs, and a transaction can't nest.
            assert_eq!(code(db.get("todos", "t1")), "invalid");
            assert_eq!(code(db.transaction(|_| Ok::<_, Error>(()))), "invalid");
            assert_eq!(code(db.close()), "invalid");
            tx.count("todos", None) // reads see the writes
        })
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(db.count("todos", None).unwrap(), 2);

    // A function that fails writes nothing, and its own error comes back.
    let failed: Result<(), Box<dyn std::error::Error>> = db.transaction(|tx| {
        tx.delete("todos", "t1")?;
        Err("stop".into())
    });
    assert_eq!(failed.unwrap_err().to_string(), "stop");
    assert_eq!(db.count("todos", None).unwrap(), 2);

    // A write that is refused leaves the transaction open.
    db.transaction(|tx| {
        assert_eq!(code(tx.insert("todos", "t1", &json!({}))), "exists");
        tx.insert("todos", "t3", &json!({ "n": 3 }))
    })
    .unwrap();
    assert_eq!(db.count("todos", None).unwrap(), 3);

    // A `tx` kept past its function no longer works.
    let mut kept = None;
    db.transaction(|tx| {
        kept = Some(tx.clone());
        Ok::<_, Error>(())
    })
    .unwrap();
    assert_eq!(code(kept.unwrap().get("todos", "t1")), "invalid");

    // A function that panics ends its transaction, so the database goes on working.
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        db.transaction(|tx| {
            tx.delete("todos", "t1")?;
            if true {
                panic!("the function panicked");
            }
            Ok::<_, Error>(())
        })
    }));
    assert!(panicked.is_err());
    assert_eq!(db.count("todos", None).unwrap(), 3);
}

#[test]
fn copies_merge_diff_and_sync() {
    let ours = open("a");
    ours.insert("todos", "t1", &json!({ "title": "Buy milk", "done": false })).unwrap();
    ours.insert("todos", "t2", &json!({ "title": "Ship", "done": false })).unwrap();
    let base = Database::from_bytes(ours.to_bytes().unwrap(), "base").unwrap();
    let theirs = Database::from_bytes(ours.to_bytes().unwrap(), "b").unwrap();
    assert_eq!(ours.size_bytes().unwrap(), ours.to_bytes().unwrap().len() as u64);

    ours.update("todos", "t1", &json!({ "title": "Buy oat milk" })).unwrap();
    theirs.update("todos", "t1", &json!({ "title": "Buy soy milk" })).unwrap();
    theirs.delete("todos", "t2").unwrap();

    let differences = ours.diff(&theirs).unwrap();
    assert_eq!(differences.as_array().unwrap().len(), 2);
    assert_eq!(differences[0]["id"], "t1");
    let compared = record_diff(differences[0]["before"].as_str(), differences[0]["after"].as_str()).unwrap();
    assert_eq!(
        compared["fields"],
        json!({ "title": { "before": "Buy oat milk", "after": "Buy soy milk" } })
    );

    let conflicts = ours.conflicts(&theirs, &base).unwrap();
    assert_eq!(conflicts[0]["field"], "title");
    assert_eq!(conflicts[0]["base"], "Buy milk");
    assert_eq!(code(ours.conflicts(&theirs, &theirs)), "invalid");

    // A database holds nothing that differs from itself. A second handle is the same database.
    assert_eq!(ours.diff(&ours.clone()).unwrap(), json!([]));
    assert_eq!(ours.merge_from(&ours).unwrap(), json!([]));

    let merged = ours.merge_from(&theirs).unwrap();
    assert_eq!(merged.as_array().unwrap().len(), 2);
    assert_eq!(ours.state("todos", "t2").unwrap(), json!({ "kind": "deleted" }));

    // The other way, as a sync. Each request and answer is JSON, as it would travel.
    ours.insert("todos", "t4", &json!({ "title": "Rest" })).unwrap();
    let synced = theirs.sync(|request| ours.answer_sync(request)).unwrap();
    assert_eq!(synced["same"], true);
    assert_eq!(synced["changed"], json!([{ "collection": "todos", "id": "t4" }]));
    assert_eq!(theirs.root().unwrap(), ours.root().unwrap());
    assert_eq!(
        theirs.sync(|request| ours.answer_sync(request)).unwrap(),
        json!({ "changed": [], "same": true })
    );

    // An exchange that fails gives its own error back.
    theirs.insert("todos", "t3", &json!({ "title": "More" })).unwrap();
    let offline: Result<Json, Box<dyn std::error::Error>> = theirs.sync(|_| Err("offline".into()));
    assert_eq!(offline.unwrap_err().to_string(), "offline");

    // The same sync, one step at a time.
    let mut syncer = ours.start_sync().unwrap();
    let synced = loop {
        let reply = theirs.answer_sync(&syncer.request().to_json()).unwrap();
        let synced = ours.sync_step(&mut syncer, &reply).unwrap();
        if !synced.is_null() {
            break synced;
        }
    };
    assert_eq!(synced["same"], json!(true));
    assert_eq!(
        ours.get("todos", "t3").unwrap().as_deref().map(parsed),
        Some(json!({ "title": "More" }))
    );

    // One record, by hand.
    let change = ours.change("todos", "t1").unwrap().unwrap();
    let fresh = open("c");
    assert_eq!(
        fresh.merge(&json!([change])).unwrap(),
        json!([{ "collection": "todos", "id": "t1" }])
    );
    assert_eq!(fresh.changes().unwrap(), json!([change]));
    assert_eq!(ours.change("todos", "none").unwrap(), None);
    ours.verify().unwrap();
}

#[test]
fn a_record_text_takes_apart_and_goes_back_together() {
    let db = open("a");
    db.insert("todos", "t1", &json!({ "title": "Buy milk", "tags": ["home"] })).unwrap();
    let record = db.change("todos", "t1").unwrap().unwrap()["record"].as_str().unwrap().to_owned();
    let fields = record_fields(&record).unwrap().unwrap();
    assert_eq!(fields[1], json!({ "name": "title", "stamp": "1.a", "json": "\"Buy milk\"" }));
    assert_eq!(record_text(&fields).unwrap(), record);
    assert_eq!(record_fields("deleted").unwrap(), None);
    assert_eq!(
        code(record_text(&json!([{ "name": "a b", "stamp": "1.a", "json": "1" }]))),
        "invalid"
    );
}

#[test]
fn a_closed_database_refuses_every_call() {
    let db = open("a");
    let other = db.clone();
    db.close().unwrap();
    db.close().unwrap(); // closing twice does nothing
    assert_eq!(code(other.get("todos", "t1")), "closed");
    assert_eq!(code(other.root()), "closed");
    assert_eq!(code(other.transaction(|_| Ok::<_, Error>(()))), "closed");
}

#[test]
fn threads_share_a_database() {
    let db = open("a");
    let other = open("b");
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let (db, other) = (&db, &other);
            scope.spawn(move || {
                for n in 0..50 {
                    let id = format!("{thread}-{n}");
                    db.insert("todos", &id, &json!({ "n": n })).unwrap();
                    other.insert("notes", &id, &json!({ "n": n })).unwrap();
                    // Each pair of threads names the two databases the other way round.
                    match thread % 2 {
                        0 => db.merge_from(other).unwrap(),
                        _ => other.merge_from(db).unwrap(),
                    };
                }
            });
        }
    });
    db.merge_from(&other).unwrap();
    other.merge_from(&db).unwrap();
    assert_eq!(db.count("todos", None).unwrap(), 200);
    assert_eq!(db.count("notes", None).unwrap(), 200);
    assert_eq!(db.root().unwrap(), other.root().unwrap());
}

#[test]
fn a_call_from_another_thread_waits_for_a_transaction() {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let db = open("a");
    let other = open("b");
    other.insert("todos", "theirs", &json!({ "n": 0 })).unwrap();
    let (inside, is_inside) = channel();
    let (go_on, may_go_on) = channel::<()>();
    let (done, is_done) = channel();
    std::thread::scope(|scope| {
        let db = &db;
        scope.spawn(move || {
            db.transaction(|tx| -> Result<(), Error> {
                tx.insert("todos", "first", &json!({ "n": 1 }))?;
                // Inside the function, a call on the database itself is still refused at once.
                assert_eq!(code(db.count("todos", None)), "invalid");
                inside.send(()).unwrap();
                may_go_on.recv().unwrap();
                tx.insert("todos", "second", &json!({ "n": 2 }))
            })
            .unwrap();
        });
        is_inside.recv().unwrap();
        // Each of these waits. None fails, and none runs between the transaction's writes and its
        // commit. A call that takes two databases waits without keeping the other one locked.
        let waiters = [
            scope.spawn(|| db.insert("todos", "third", &json!({ "n": 3 })).map(|()| 0)),
            scope.spawn(|| db.count("todos", None)),
            scope.spawn(|| db.merge_from(&other).map(|_| 0)),
            scope.spawn(|| db.transaction(|tx| tx.count("todos", None))),
        ];
        let done = &done;
        for waiter in waiters {
            scope.spawn(move || done.send(waiter.join().unwrap()).unwrap());
        }
        assert!(is_done.recv_timeout(Duration::from_millis(200)).is_err(), "a call did not wait");
        other.insert("todos", "meanwhile", &json!({ "n": 4 })).unwrap(); // not locked by a waiter
        go_on.send(()).unwrap();
        for _ in 0..4 {
            let count = is_done.recv_timeout(Duration::from_secs(10)).expect("a call never ran").unwrap();
            assert!(count == 0 || count >= 2, "a call saw half a transaction: {count} records");
        }
    });
    assert_eq!(db.count("todos", None).unwrap(), 5);
}

#[test]
fn a_transaction_that_fails_or_panics_lets_the_next_call_through() {
    let db = open("a");
    let failed: Result<(), Error> = db.transaction(|tx| {
        tx.insert("todos", "t1", &json!({}))?;
        Err(Error::Invalid("stop".into()))
    });
    assert!(failed.is_err());
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), Error> = db.transaction(|_| panic!("stop"));
    }));
    assert!(panicked.is_err());
    assert_eq!(db.count("todos", None).unwrap(), 0);
}

#[test]
fn records_cross_as_the_json_they_were_written_as() {
    let db = open("a");
    // Names and IDs that JSON must escape, and values of every kind.
    let tricky =
        json!({ "quote\"d": "say \"hi\"\n", "back\\slash": [1, 2.5, null], "ünï": { "nested": true }, "big": 18446744073709551615u64 });
    db.insert("todos", "id\"1", &tricky).unwrap();
    assert_eq!(db.get("todos", "id\"1").unwrap().as_deref().map(parsed), Some(tricky.clone()));
    let found = parsed(&db.query("todos", None).unwrap());
    assert_eq!(found, json!([{ "id": "id\"1", "values": tricky }]));
    db.insert("todos", "empty", &json!({})).unwrap();
    assert_eq!(db.get("todos", "empty").unwrap().as_deref().map(parsed), Some(json!({})));
}

#[test]
fn a_sorted_query_takes_its_page_from_the_whole_order() {
    let db = open("a");
    for i in 0..50 {
        // Ranks repeat, so the ID settles ties.
        db.insert("todos", &format!("t{i:02}"), &json!({ "rank": (i * 7) % 10 })).unwrap();
    }
    let page = |options: Json| -> Vec<String> {
        let found = parsed(&db.query("todos", Some(&options)).unwrap());
        found
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let all = page(json!({ "orderBy": [{ "rank": "desc" }] }));
    assert_eq!(all.len(), 50);
    for (offset, limit) in [(0, 1), (0, 7), (3, 7), (45, 10), (49, 1), (50, 5), (0, 50)] {
        let expected: Vec<String> = all.iter().skip(offset).take(limit).cloned().collect();
        assert_eq!(
            page(json!({ "orderBy": [{ "rank": "desc" }], "offset": offset, "limit": limit })),
            expected,
            "offset {offset}, limit {limit}"
        );
    }
}
