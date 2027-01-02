// Tests `api`, the JSON API that the JavaScript binding exposes, as the binding calls it.
// packages/ts/tests runs the binding itself.
#![cfg(not(target_arch = "wasm32"))]

use serde_json::{Value as Json, json};
use starling_db::api::{Database, Operations};
use starling_db::{Db, Error};

#[allow(dead_code)]
mod support;
use support::RustDb;

fn open(device: &str) -> Database {
    Database::new(Db::in_memory(device).unwrap())
}

fn code<T: std::fmt::Debug>(result: Result<T, Error>) -> &'static str {
    result.unwrap_err().code()
}

fn parsed(text: &str) -> Json {
    serde_json::from_str(text).unwrap()
}

/// A database that holds `t1` and `t2`.
fn two_todos() -> Database {
    let db = open("a");
    db.insert("todos", "t1", json!({ "n": 1 })).unwrap();
    db.insert("todos", "t2", json!({ "n": 2 })).unwrap();
    db
}

#[test]
fn a_transaction_commits_its_writes_together_and_its_reads_see_them() {
    let db = open("a");
    let count = db
        .transaction(|tx| {
            tx.insert("todos", "t1", json!({ "n": 1 }))?;
            tx.insert("todos", "t2", json!({ "n": 2 }))?;
            tx.count("todos", None)
        })
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(db.count("todos", None).unwrap(), 2);
}

#[test]
fn the_database_itself_is_refused_while_a_transaction_runs() {
    let db = two_todos();
    db.transaction(|_| {
        assert_eq!(code(db.get("todos", "t1")), "invalid");
        assert_eq!(code(db.transaction(|_| Ok::<_, Error>(()))), "invalid");
        assert_eq!(code(db.close()), "invalid");
        Ok::<_, Error>(())
    })
    .unwrap();
}

#[test]
fn a_transaction_whose_function_fails_or_panics_writes_nothing() {
    let db = two_todos();
    let failed: Result<(), Box<dyn std::error::Error>> = db.transaction(|tx| {
        tx.delete("todos", "t1")?;
        Err("stop".into())
    });
    assert_eq!(failed.unwrap_err().to_string(), "stop");
    assert_eq!(db.count("todos", None).unwrap(), 2);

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
    assert_eq!(db.count("todos", None).unwrap(), 2);
}

#[test]
fn a_refused_write_leaves_its_transaction_open() {
    let db = two_todos();
    db.transaction(|tx| {
        assert_eq!(code(tx.insert("todos", "t1", json!({}))), "exists");
        tx.insert("todos", "t3", json!({ "n": 3 }))
    })
    .unwrap();
    assert_eq!(db.count("todos", None).unwrap(), 3);
}

#[test]
fn records_cross_as_the_json_they_were_written_as() {
    let db = open("a");
    // Names and IDs that JSON must escape, and values of every kind.
    let tricky =
        json!({ "quote\"d": "say \"hi\"\n", "back\\slash": [1, 2.5, null], "ünï": { "nested": true }, "big": 18446744073709551615u64 });
    db.insert("todos", "id\"1", tricky.clone()).unwrap();
    assert_eq!(db.get("todos", "id\"1").unwrap().as_deref().map(parsed), Some(tricky.clone()));
    let found = parsed(&db.query("todos", None).unwrap());
    assert_eq!(found, json!([{ "id": "id\"1", "values": tricky }]));
    db.insert("todos", "empty", json!({})).unwrap();
    assert_eq!(db.get("todos", "empty").unwrap().as_deref().map(parsed), Some(json!({})));
}
