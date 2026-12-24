// Tests `api`, the JSON API that a binding to another language exposes, as a binding would call it.
// Native only. tests/web.rs runs the JavaScript binding in a browser.
#![cfg(not(target_arch = "wasm32"))]

use serde_json::{Value as Json, json};
use starlingdb::Error;
use starlingdb::api::{Database, Operations};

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
    assert_eq!(
        code(db.answer_sync(&json!({ "v": 1, "changes": [{ "collection": "todos" }] }))),
        "invalid"
    );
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
fn copies_sync() {
    let ours = open("a");
    ours.insert("todos", "t1", &json!({ "title": "Buy milk", "done": false })).unwrap();
    ours.insert("todos", "t2", &json!({ "title": "Ship", "done": false })).unwrap();
    let theirs = Database::from_bytes(ours.to_bytes().unwrap(), "b").unwrap();
    assert_eq!(ours.size_bytes().unwrap(), ours.to_bytes().unwrap().len() as u64);

    ours.update("todos", "t1", &json!({ "title": "Buy oat milk" })).unwrap();
    theirs.update("todos", "t1", &json!({ "title": "Buy soy milk" })).unwrap();
    theirs.delete("todos", "t2").unwrap();

    ours.insert("todos", "t4", &json!({ "title": "Rest" })).unwrap();
    theirs.insert("todos", "t3", &json!({ "title": "More" })).unwrap();
    // Each request and answer is JSON, as it would travel.
    let mut syncer = ours.start_sync().unwrap();
    let mut changed = Vec::new();
    let same = loop {
        let reply = theirs.answer_sync(&syncer.request().to_json()).unwrap();
        let step = ours.sync_step(&mut syncer, &reply).unwrap();
        changed.extend(step.changed.into_iter().map(|record| record.id));
        if let Some(same) = step.same {
            break same;
        }
    };
    changed.sort();
    assert!(same);
    assert_eq!(changed, ["t1", "t2", "t3"]);
    assert_eq!(ours.state("todos", "t2").unwrap(), json!({ "kind": "deleted" }));
    assert_eq!(theirs.root().unwrap(), ours.root().unwrap());
    assert_eq!(
        ours.get("todos", "t3").unwrap().as_deref().map(parsed),
        Some(json!({ "title": "More" }))
    );

    ours.verify().unwrap();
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
