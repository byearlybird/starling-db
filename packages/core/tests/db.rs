// Native only. The browser build has its own tests in tests/web.rs.
#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;

use serde_json::{Value as Json, json};
use starlingdb::records::{compare, decode, encode};
use starlingdb::{Change, Changed, Conflict, Db, Error, Field, Filter, Query, Record, RecordDiff, Scalar, Side, Stamp, State};

fn temp_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("starlingdb-db-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn open(name: &str, device: &str) -> Db {
    Db::open(temp_path(name), device).unwrap()
}

/// The IDs a query finds among a fixed set of records with mixed and missing values.
fn ids(db: &mut Db, query: Json) -> Vec<String> {
    let found = db.begin().query("items", &Query::parse(&query).unwrap()).unwrap();
    found.into_iter().map(|record| record.id).collect()
}

fn mixed_items(name: &str) -> Db {
    let mut db = open(name, "laptop");
    let mut tx = db.begin();
    tx.insert("items", "a", json!({ "rank": 2, "tag": "x", "note": null })).unwrap();
    tx.insert("items", "b", json!({ "rank": 10, "tag": "y" })).unwrap();
    tx.insert("items", "c", json!({ "rank": "10", "tag": "x" })).unwrap();
    tx.insert("items", "d", json!({ "rank": true, "tag": "y", "note": "n" })).unwrap();
    tx.insert("items", "e", json!({ "rank": [1], "tag": "x" })).unwrap();
    tx.insert("items", "f", json!({ "rank": 2.0, "tag": "z" })).unwrap();
    tx.insert("items", "g", json!({ "rank": null })).unwrap();
    tx.insert("other", "a", json!({ "rank": 2 })).unwrap();
    tx.insert("items", "gone", json!({ "rank": 2, "tag": "x" })).unwrap();
    tx.delete("items", "gone").unwrap();
    tx.commit().unwrap();
    db
}

#[test]
fn queries_filter_by_equality_and_ranges() {
    let mut db = mixed_items("filter");
    assert_eq!(ids(&mut db, json!({})), ["a", "b", "c", "d", "e", "f", "g"]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": "x" } })), ["a", "c", "e"]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": "x", "rank": 2 } })), ["a"]);
    // Numbers compare by value, and never equal a string or a boolean.
    assert_eq!(ids(&mut db, json!({ "where": { "rank": 2 } })), ["a", "f"]);
    assert_eq!(ids(&mut db, json!({ "where": { "rank": "10" } })), ["c"]);
    // Null is a value. A missing field matches nothing.
    assert_eq!(ids(&mut db, json!({ "where": { "note": null } })), ["a"]);
    // Ranges match only values of the bound's type.
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "gte": 2, "lt": 10 } } })), ["a", "f"]);
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "gt": 2 } } })), ["b"]);
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "lte": "10" } } })), ["c"]);
    assert_eq!(
        ids(&mut db, json!({ "where": { "any": [{ "tag": "z" }, { "rank": { "gt": 2 } }] } })),
        ["b", "f"]
    );
    assert_eq!(ids(&mut db, json!({ "limit": 2 })), ["a", "b"]);
}

#[test]
fn queries_filter_by_not_in_and_the_start_of_strings() {
    let mut db = mixed_items("tests");
    // "g" has no tag, so it is neither "x" nor not "x".
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "not": "x" } } })), ["b", "d", "f"]);
    // The array in "e" counts as no value at all. Every other rank is a value other than 2.
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "not": 2 } } })), ["b", "c", "d", "g"]);
    assert_eq!(
        ids(&mut db, json!({ "where": { "rank": { "in": [10, "10", null] } } })),
        ["b", "c", "g"]
    );
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "in": [] } } })), [] as [&str; 0]);
    assert_eq!(
        ids(&mut db, json!({ "where": { "tag": { "in": ["y", "z"], "not": "z" } } })),
        ["b", "d"]
    );

    let mut tx = db.begin();
    tx.insert("items", "h", json!({ "tag": "Home office" })).unwrap();
    tx.insert("items", "i", json!({ "tag": "home" })).unwrap();
    tx.insert("items", "j", json!({ "tag": 1 })).unwrap();
    tx.commit().unwrap();
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "startsWith": "ho" } } })), ["i"]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "startsWith": "" } } })).len(), 8);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "endsWith": "office" } } })), ["h"]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "endsWith": "Home" } } })), [] as [&str; 0]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "includes": "me o" } } })), ["h"]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "includes": "ome" } } })), ["h", "i"]);
    assert_eq!(
        ids(&mut db, json!({ "where": { "tag": { "includes": "om", "endsWith": "e" } } })),
        ["h", "i"]
    );
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "includes": "1" } } })), [] as [&str; 0]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "endsWith": "" } } })).len(), 8);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": { "includes": "" } } })).len(), 8);
}

#[test]
fn queries_filter_by_what_an_array_contains() {
    let mut db = mixed_items("contains");
    let mut tx = db.begin();
    tx.insert("items", "h", json!({ "rank": ["home", 3, null, ["deep"]] })).unwrap();
    tx.insert("items", "i", json!({ "rank": [] })).unwrap();
    tx.commit().unwrap();

    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "contains": 1 } } })), ["e"]);
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "contains": "home" } } })), ["h"]);
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "contains": null } } })), ["h"]);
    assert_eq!(
        ids(&mut db, json!({ "where": { "rank": { "contains": 3.0 }, "tag": "x" } })),
        [] as [&str; 0]
    );
    // No match for a value of another type, or for one nested deeper.
    // No match either for a field that holds the value itself, not an array of it ("a" and "f").
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "contains": "1" } } })), [] as [&str; 0]);
    assert_eq!(
        ids(&mut db, json!({ "where": { "rank": { "contains": "deep" } } })),
        [] as [&str; 0]
    );
    assert_eq!(ids(&mut db, json!({ "where": { "rank": { "contains": 2 } } })), [] as [&str; 0]);
    assert_eq!(
        ids(
            &mut db,
            json!({ "where": { "any": [{ "rank": { "contains": 3 } }, { "rank": { "contains": 1 } }] } })
        ),
        ["e", "h"]
    );
}

#[test]
fn queries_nest_any_and_all() {
    let mut db = mixed_items("nested");
    assert_eq!(
        ids(
            &mut db,
            json!({ "where": { "tag": "x", "any": [{ "rank": 2 }, { "rank": "10" }] } })
        ),
        ["a", "c"]
    );
    let deeper = json!({ "where": { "any": [
        { "all": [{ "tag": "y" }, { "any": [{ "rank": 10 }, { "rank": true }] }] },
        { "tag": "z" },
    ] } });
    assert_eq!(ids(&mut db, deeper), ["b", "d", "f"]);
    // Two `any`s on one record. One object cannot hold two `any` keys, so `all` wraps them.
    let both = json!({ "where": { "all": [
        { "any": [{ "tag": "x" }, { "tag": "z" }] },
        { "any": [{ "rank": 2 }, { "note": "n" }] },
    ] } });
    assert_eq!(ids(&mut db, both), ["a", "f"]);
}

#[test]
fn fields_named_any_or_all_can_still_be_tested() {
    let mut db = Db::in_memory("laptop").unwrap();
    let mut tx = db.begin();
    tx.insert("items", "a", json!({ "any": 1, "all": "xy" })).unwrap();
    tx.insert("items", "b", json!({ "any": 2 })).unwrap();
    tx.commit().unwrap();
    assert_eq!(ids(&mut db, json!({ "where": { "any": 1 } })), ["a"]);
    assert_eq!(ids(&mut db, json!({ "where": { "any": { "gt": 1 } } })), ["b"]);
    assert_eq!(ids(&mut db, json!({ "where": { "all": { "startsWith": "x" } } })), ["a"]);
}

#[test]
fn queries_order_by_one_field_then_by_id() {
    let mut db = mixed_items("order");
    // The order is null, false, true, numbers, strings. "e" holds an array and is left out.
    assert_eq!(
        ids(&mut db, json!({ "orderBy": { "rank": "asc" } })),
        ["g", "d", "a", "f", "b", "c"]
    );
    assert_eq!(
        ids(&mut db, json!({ "orderBy": { "rank": "desc" }, "limit": 4 })),
        ["c", "b", "f", "a"]
    );
    assert_eq!(
        ids(&mut db, json!({ "where": { "tag": "x" }, "orderBy": { "note": "asc" } })),
        ["a"]
    );
}

#[test]
fn queries_order_by_several_fields_each_in_its_direction_then_by_id() {
    let mut db = mixed_items("orders");
    // Tags are x: a, c, e; y: b, d; z: f. "g" has no tag and "e" has an array in rank, so both
    // are left out.
    let by = |orders: Json| json!({ "orderBy": orders });
    let tag_then_rank = by(json!([{ "tag": "asc" }, { "rank": "desc" }]));
    assert_eq!(ids(&mut db, tag_then_rank.clone()), ["c", "a", "b", "d", "f"]);
    assert_eq!(db.begin().count("items", &Query::parse(&tag_then_rank).unwrap()).unwrap(), 5);
    assert_eq!(
        ids(&mut db, by(json!([{ "tag": "desc" }, { "rank": "asc" }]))),
        ["f", "d", "b", "a", "c"]
    );
    // An array of one order is that order.
    assert_eq!(ids(&mut db, by(json!([{ "rank": "asc" }]))), ["g", "d", "a", "f", "b", "c"]);

    // Records equal in every field come in ID order, in the last field's direction.
    let mut tx = db.begin();
    tx.insert("items", "a2", json!({ "rank": 2, "tag": "x" })).unwrap();
    tx.commit().unwrap();
    let page = |tag: &str, rank: &str| json!({ "orderBy": [{ "tag": tag }, { "rank": rank }], "limit": 3 });
    assert_eq!(ids(&mut db, page("asc", "asc")), ["a", "a2", "c"]);
    assert_eq!(ids(&mut db, page("desc", "asc")), ["f", "d", "b"]);
    assert_eq!(ids(&mut db, page("asc", "desc")), ["c", "a2", "a"]);
}

#[test]
fn pages_follow_the_querys_order_and_count_gives_their_total() {
    let mut db = mixed_items("pages");
    let count = |db: &mut Db, query: serde_json::Value| db.begin().count("items", &Query::parse(&query).unwrap()).unwrap();

    assert_eq!(ids(&mut db, json!({ "offset": 2, "limit": 3 })), ["c", "d", "e"]);
    assert_eq!(ids(&mut db, json!({ "offset": 6, "limit": 3 })), ["g"]);
    assert_eq!(ids(&mut db, json!({ "offset": 7 })), [] as [&str; 0]);
    assert_eq!(ids(&mut db, json!({ "where": { "tag": "x" }, "offset": 1 })), ["c", "e"]);
    assert_eq!(count(&mut db, json!({ "offset": 2, "limit": 3 })), 7);
    assert_eq!(count(&mut db, json!({ "where": { "tag": "x" } })), 3);

    // "e" holds an array in rank, so an order by rank leaves it out of the pages and of the total.
    let by_rank = json!({ "orderBy": { "rank": "desc" }, "offset": 2, "limit": 2 });
    assert_eq!(ids(&mut db, by_rank.clone()), ["f", "a"]);
    assert_eq!(count(&mut db, by_rank), 6);
}

#[test]
fn queries_that_cannot_be_read_are_refused() {
    for query in [
        json!({ "where": {} }),
        json!({ "where": [] }),
        json!({ "where": [{ "rank": 2 }] }),
        json!({ "where": { "rank": { "ge": 2 } } }),
        json!({ "where": { "rank": { "gt": true } } }),
        json!({ "where": { "rank": [1] } }),
        json!({ "where": { "rank": {} } }),
        json!({ "where": { "rank": { "not": [1] } } }),
        json!({ "where": { "rank": { "in": 1 } } }),
        json!({ "where": { "rank": { "in": [[1]] } } }),
        json!({ "where": { "rank": { "startsWith": 1 } } }),
        json!({ "where": { "rank": { "endsWith": 1 } } }),
        json!({ "where": { "rank": { "includes": ["x"] } } }),
        json!({ "where": { "rank": { "like": "x" } } }),
        json!({ "where": { "rank": { "contains": [1] } } }),
        json!({ "where": { "any": [] } }),
        json!({ "where": { "all": [1] } }),
        json!({ "where": { "any": [[]] } }),
        json!({ "where": { "all": [{ "rank": { "ge": 2 } }] } }),
        json!({ "wher": { "rank": 1 } }),
        json!({ "limit": 0 }),
        json!({ "offset": -1 }),
        json!({ "offset": 1.5 }),
        json!({ "orderBy": { "rank": "up" } }),
        json!({ "orderBy": [] }),
        json!({ "orderBy": {} }),
        json!({ "orderBy": { "rank": "asc", "tag": "asc" } }),
        json!({ "orderBy": { "field": "rank" } }),
        json!({ "orderBy": [{ "rank": "asc" }, "tag"] }),
        json!({ "orderBy": [[{ "rank": "asc" }]] }),
    ] {
        assert!(matches!(Query::parse(&query), Err(Error::Invalid(_))), "{query}");
    }
}

#[test]
fn counts_group_by_value_and_sum_to_the_matches() {
    let mut db = mixed_items("count");
    let counts = db.begin().count_by("items", "rank", None).unwrap();
    let expected = BTreeMap::from([
        (None, 1), // the array
        (Some(Scalar::Null), 1),
        (Some(Scalar::Bool(true)), 1),
        (Some(Scalar::Number(2.0)), 2),
        (Some(Scalar::Number(10.0)), 1),
        (Some(Scalar::Text("10".into())), 1),
    ]);
    assert_eq!(counts, expected);

    let filter = Filter::parse(&json!({ "tag": "x" })).unwrap();
    let by_note = db.begin().count_by("items", "note", Some(&filter)).unwrap();
    assert_eq!(by_note, BTreeMap::from([(None, 2), (Some(Scalar::Null), 1)]));
}

#[test]
fn writes_keep_ids_unique_and_deletions_final() {
    let mut db = open("writes", "laptop");
    let mut tx = db.begin();
    assert_eq!(tx.state("todos", "t1").unwrap(), State::Absent);
    assert!(matches!(tx.update("todos", "t1", json!({ "done": true })), Err(Error::NotFound(_))));
    // A record that was never here cannot be deleted, so a mistyped ID retires nothing.
    assert!(matches!(tx.delete("todos", "t1"), Err(Error::NotFound(_))));
    assert_eq!(tx.state("todos", "t1").unwrap(), State::Absent);
    tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false })).unwrap();
    assert!(matches!(tx.insert("todos", "t1", json!({})), Err(Error::Exists(_))));
    assert!(matches!(tx.insert("todos", "t2", json!("not an object")), Err(Error::Invalid(_))));
    assert!(matches!(tx.insert("todos", "a/b", json!({})), Err(Error::Invalid(_))));
    tx.update("todos", "t1", json!({ "done": true })).unwrap();
    // A transaction reads its own writes.
    assert_eq!(
        tx.get("todos", "t1").unwrap(),
        json!({ "title": "Buy milk", "done": true }).as_object().cloned()
    );
    tx.commit().unwrap();

    let mut tx = db.begin();
    tx.delete("todos", "t1").unwrap();
    assert_eq!(tx.state("todos", "t1").unwrap(), State::Deleted);
    assert_eq!(tx.get("todos", "t1").unwrap(), None);
    assert!(matches!(tx.insert("todos", "t1", json!({})), Err(Error::Deleted(_))));
    assert!(matches!(tx.update("todos", "t1", json!({})), Err(Error::Deleted(_))));
    tx.delete("todos", "t1").unwrap(); // deleting again changes nothing
    assert_eq!(tx.state("todos", "t1").unwrap(), State::Deleted);
}

#[test]
fn records_survive_reopening() {
    let path = temp_path("reopen");
    let mut db = Db::open(&path, "laptop").unwrap();
    let mut tx = db.begin();
    tx.insert("todos", "t1", json!({ "title": "Buy milk", "body": "x".repeat(2000) }))
        .unwrap();
    tx.commit().unwrap();
    let root = db.root();
    drop(db);

    let mut db = Db::open(&path, "laptop").unwrap();
    assert_eq!(db.root(), root);
    assert_eq!(db.begin().get("todos", "t1").unwrap().unwrap()["title"], "Buy milk");
}

#[test]
fn a_file_opens_once_at_a_time() {
    let path = temp_path("lock");
    let db = Db::open(&path, "laptop").unwrap();
    // `Busy` is its own kind of error. So a caller can tell a file to wait for from a file it cannot
    // use.
    assert!(matches!(Db::open(&path, "laptop"), Err(Error::Busy(_))));
    drop(db);
    Db::open(&path, "laptop").unwrap();
}

#[test]
fn concurrent_edits_merge_per_field_and_deletion_wins() {
    let (mut laptop, mut phone) = (open("merge-laptop", "laptop"), open("merge-phone", "phone"));
    let mut tx = laptop.begin();
    tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false, "list": "home" }))
        .unwrap();
    tx.insert("todos", "t2", json!({ "title": "Call Sam" })).unwrap();
    tx.insert("todos", "t4", json!({ "title": "Ship", "done": false })).unwrap();
    tx.commit().unwrap();
    phone.merge_from(&mut laptop).unwrap();
    assert_eq!(phone.root(), laptop.root());

    let mut tx = laptop.begin();
    tx.update("todos", "t1", json!({ "title": "Buy oat milk", "list": "shop" }))
        .unwrap();
    tx.update("todos", "t1", json!({ "list": "errands" })).unwrap(); // written twice: the later stamp
    tx.delete("todos", "t2").unwrap();
    tx.update("todos", "t4", json!({ "title": "Ship it" })).unwrap();
    tx.commit().unwrap();
    let mut tx = phone.begin();
    tx.update("todos", "t1", json!({ "done": true, "list": "town" })).unwrap();
    tx.update("todos", "t2", json!({ "title": "Call Sam back" })).unwrap();
    tx.insert("todos", "t3", json!({ "title": "New on the phone" })).unwrap();
    tx.update("todos", "t4", json!({ "done": true })).unwrap();
    tx.commit().unwrap();

    laptop.merge_from(&mut phone).unwrap();
    phone.merge_from(&mut laptop).unwrap();
    assert_eq!(phone.root(), laptop.root());
    let mut tx = phone.begin();
    // Each field holds the value of the copy that wrote it. Both copies wrote `list`. The laptop
    // wrote it twice, so the laptop's stamp is later.
    assert_eq!(
        tx.get("todos", "t1").unwrap(),
        json!({ "title": "Buy oat milk", "done": true, "list": "errands" })
            .as_object()
            .cloned()
    );
    assert_eq!(tx.state("todos", "t2").unwrap(), State::Deleted);
    assert!(tx.get("todos", "t3").unwrap().is_some());
    assert_eq!(
        tx.get("todos", "t4").unwrap(),
        json!({ "title": "Ship it", "done": true }).as_object().cloned()
    );
}

#[test]
fn stores_converge_whatever_order_they_merge_in() {
    let mut devices = ["a", "b", "c"].map(|device| open(&format!("converge-{device}"), device));
    let mut seed: u64 = 7;
    let mut random = |below: u64| {
        seed = seed * 48271 % 2147483647;
        seed % below
    };
    for round in 0..40 {
        for device in &mut devices {
            let mut tx = device.begin();
            for _ in 0..5 {
                let id = format!("r{}", random(30));
                let value = json!({ format!("f{}", random(3)): random(1000) });
                match (tx.state("things", &id).unwrap(), random(10)) {
                    (State::Absent, _) => tx.insert("things", &id, value).unwrap(),
                    (State::Live(_), 0) => tx.delete("things", &id).unwrap(),
                    (State::Live(_), _) => tx.update("things", &id, value).unwrap(),
                    (State::Deleted, _) => {}
                }
            }
            tx.commit().unwrap();
        }
        // Merge a different pair, in a different direction, each round.
        let (from, to) = [(0, 1), (2, 0), (1, 2), (1, 0)][round % 4];
        let [a, b, c] = &mut devices;
        let mut all = [a, b, c];
        let (from, to) = if from < to {
            let (left, right) = all.split_at_mut(to);
            (&mut *left[from], &mut *right[0])
        } else {
            let (left, right) = all.split_at_mut(from);
            (&mut *right[0], &mut *left[to])
        };
        to.merge_from(from).unwrap();
    }
    let [a, b, c] = &mut devices;
    // Two orders of the same merges.
    a.merge_from(b).unwrap();
    a.merge_from(c).unwrap();
    c.merge_from(b).unwrap();
    c.merge_from(a).unwrap();
    b.merge_from(c).unwrap();
    assert!(a.root().is_some());
    assert_eq!(a.root(), c.root());
    assert_eq!(a.root(), b.root());
    let everything = Query::default();
    assert_eq!(
        a.begin().query("things", &everything).unwrap(),
        b.begin().query("things", &everything).unwrap()
    );
}

#[test]
fn every_record_as_changes_brings_another_store_up_to_date() {
    let (mut laptop, mut phone) = (open("changes-laptop", "laptop"), open("changes-phone", "phone"));
    let mut tx = laptop.begin();
    for i in 0..2000 {
        tx.insert("todos", &format!("t{i:04}"), json!({ "title": format!("todo {i}"), "done": false }))
            .unwrap();
    }
    tx.insert("notes", "n1", json!({ "body": "new" })).unwrap();
    tx.delete("todos", "t1000").unwrap();
    tx.commit().unwrap();
    // Every record, deleted ones too, in key order.
    let all = laptop.changes();
    let all = all.unwrap();
    assert_eq!(all.len(), 2001);
    let names: Vec<String> = all.iter().map(|change| format!("{}/{}", change.collection, change.id)).collect();
    assert!(names.is_sorted());
    assert_eq!(names[0], "notes/n1");

    // Applied twice and out of order, the result is the same.
    let reversed: Vec<_> = all.iter().rev().cloned().collect();
    phone.merge(&reversed).unwrap();
    phone.merge(&all).unwrap();
    assert_eq!(phone.root(), laptop.root());
    assert_eq!(phone.changes().unwrap(), all);
}

#[test]
fn a_merge_reports_the_records_it_changed() {
    let (mut laptop, mut phone) = (open("changed-laptop", "laptop"), open("changed-phone", "phone"));
    let names = |changed: Vec<Changed>| -> Vec<String> {
        let names = changed.iter().map(|record| format!("{}/{}", record.collection, record.id));
        names.collect()
    };
    let mut tx = laptop.begin();
    tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false })).unwrap();
    tx.insert("todos", "t2", json!({ "title": "Ship" })).unwrap();
    tx.insert("notes", "n1", json!({ "body": "new" })).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        names(phone.merge_from(&mut laptop).unwrap().into_iter().map(Into::into).collect()),
        ["notes/n1", "todos/t1", "todos/t2"]
    );
    assert_eq!(
        names(phone.merge_from(&mut laptop).unwrap().into_iter().map(Into::into).collect()),
        [] as [&str; 0]
    );

    let mut tx = laptop.begin();
    tx.update("todos", "t1", json!({ "done": true })).unwrap();
    tx.delete("todos", "t2").unwrap();
    tx.commit().unwrap();
    let mut tx = phone.begin();
    tx.update("notes", "n1", json!({ "body": "newer" })).unwrap();
    tx.commit().unwrap();

    // The merge does not list the phone's own edit as changed. A change sent twice counts once.
    let mut changes = laptop.changes().unwrap();
    changes.extend(changes.clone());
    assert_eq!(names(phone.merge(&changes).unwrap()), ["todos/t1", "todos/t2"]);
    assert_eq!(names(phone.merge(&changes).unwrap()), [] as [&str; 0]);
    // A merge from a file also gives each record as it was before the merge and as it is after.
    let note = |db: &mut Db| {
        let changes = db.changes().unwrap();
        changes.into_iter().find(|change| change.id == "n1").map(|change| change.record)
    };
    let before = note(&mut laptop);
    let merged = laptop.merge_from(&mut phone).unwrap();
    let after = note(&mut laptop);
    assert_ne!(before, after);
    assert_eq!(
        merged,
        [RecordDiff {
            collection: "notes".into(),
            id: "n1".into(),
            before,
            after,
        }]
    );
    assert_eq!(phone.root(), laptop.root());
}

#[test]
fn compare_lists_the_fields_whose_values_differ() {
    let live = |fields: &[(&str, u64, Json)]| {
        let fields = fields.iter().map(|(name, counter, value)| {
            let field = Field {
                stamp: stamp(*counter, "laptop"),
                value: value.clone(),
            };
            (name.to_string(), field)
        });
        encode(&Record::Live(fields.collect()))
    };
    let before = live(&[
        ("title", 1, json!("Buy milk")),
        ("done", 1, json!(false)),
        ("due", 1, json!("today")),
    ]);
    // `title` changes, `done` is written again with the same value, `due` goes and `tags` arrives.
    let after = live(&[
        ("title", 2, json!("Buy oat milk")),
        ("done", 2, json!(false)),
        ("tags", 2, json!(["home"])),
    ]);
    let compared = compare(Some(&before), Some(&after)).unwrap();
    assert_eq!(
        compared.to_json(),
        json!({
            "before": "live",
            "after": "live",
            "fields": {
                "due": { "before": "today" },
                "tags": { "after": ["home"] },
                "title": { "before": "Buy milk", "after": "Buy oat milk" },
            },
        })
    );

    // A deleted or absent version has no fields, so every field of the other side differs.
    let deleted = encode(&Record::Deleted);
    let gone = compare(Some(&after), Some(&deleted)).unwrap();
    assert_eq!((gone.before, gone.after, gone.fields.len()), ("live", "deleted", 3));
    assert!(gone.fields.values().all(|(before, after)| before.is_some() && after.is_none()));
    let new = compare(None, Some(&after)).unwrap();
    assert_eq!((new.before, new.after, new.fields.len()), ("absent", "live", 3));
    assert!(compare(Some(&after), Some(&after)).unwrap().fields.is_empty());
}

#[test]
fn a_record_has_exactly_one_encoding() {
    // The first line is the stamp most fields hold. A field that holds another stamp spells it.
    for text in [
        "7.phone\ndone false\ntitle {\"a\":1,\"b\":[1.5,\"x y\"]}",
        "7.phone\ndone false\nlist @3.laptop \"errands\"\ntitle \"Buy milk\"",
        "7.phone\ndone @3.laptop false\ntitle \"@3.laptop is a value here\"", // as common: the higher is first
        "live",                                                               // no fields
        "deleted",
    ] {
        assert_eq!(encode(&decode(text).unwrap()), text);
    }
    for other_spelling in [
        "3.laptop\ndone @7.phone false\ntitle 1", // the lower of two stamps as common, first
        "3.laptop\ndone @7.phone false\nlist @7.phone 1\ntitle 1", // the less common stamp first
        "3.laptop\ntitle @3.laptop 1",            // a stamp spelt twice
        "live\ntitle @3.laptop 1",                // fields under the line of a record without any
        "3.laptop",                               // a stamp no field holds
        "3.laptop\ntitle @3 1",
        "3.laptop\ntitle {\"b\":1,\"a\":1}", // keys out of order
        "3.laptop\ntitle { \"a\": 1 }",      // spaces
        "3.laptop\ntitle 1e2",               // another spelling of 100.0
        "03.laptop\ntitle 1",                // a padded counter
        "3.laptop\ntitle 1\ndone false",     // fields out of order
        "3.laptop\ntitle 1\ntitle 2",        // a field twice
        "3\ntitle 1",
        "laptop\ntitle 1",
        "3.laptop\ntitle",
        "3.laptop\n",
        "deleted\n",
        "gone",
    ] {
        assert!(matches!(decode(other_spelling), Err(Error::Damaged(_))), "{other_spelling:?}");
    }
}

#[test]
fn a_merge_keeps_each_field_of_the_later_stamp_in_any_order() {
    let (mut laptop, mut phone) = (Db::in_memory("laptop").unwrap(), Db::in_memory("phone").unwrap());
    let change = |record: &str| Change {
        collection: "items".into(),
        id: "a".into(),
        record: record.into(),
    };
    let (older, newer, tied) = ("2.phone\nm 1\nn 1", "3.laptop\nn 2", "3.laptop\nn 3\no 1");
    laptop.merge(&[change(older), change(newer), change(tied)]).unwrap();
    phone.merge(&[change(tied), change(older), change(newer), change(older)]).unwrap();
    // `n` at the same stamp goes to the greater value. `m` is only the older record's, and stays.
    assert_eq!(laptop.changes().unwrap(), [change("3.laptop\nm @2.phone 1\nn 3\no 1")]);
    assert_eq!(phone.root(), laptop.root());
    // A record of only some fields leaves the others as they are.
    laptop.merge(&[change("4.phone\nm 2")]).unwrap();
    assert_eq!(laptop.changes().unwrap(), [change("3.laptop\nm @4.phone 2\nn 3\no 1")]);
    // A deletion wins whatever the stamp, and stays.
    laptop.merge(&[change("deleted"), change("9.phone\nn 4")]).unwrap();
    assert_eq!(laptop.changes().unwrap(), [change("deleted")]);
}

#[test]
fn a_suspended_transaction_resumes_with_its_writes_until_something_else_commits() {
    let mut db = open("suspend", "laptop");
    let mut tx = db.begin();
    tx.insert("todos", "t1", json!({ "title": "Buy milk" })).unwrap();
    let suspended = tx.suspend();
    // Nothing reached the database, which is free for other reads meanwhile.
    assert_eq!(db.begin().state("todos", "t1").unwrap(), State::Absent);

    let mut tx = db.resume(suspended).unwrap();
    tx.update("todos", "t1", json!({ "done": true })).unwrap();
    let suspended = tx.suspend();
    let mut tx = db.resume(suspended).unwrap();
    assert_eq!(
        tx.get("todos", "t1").unwrap(),
        json!({ "title": "Buy milk", "done": true }).as_object().cloned()
    );
    tx.commit().unwrap();
    assert!(db.begin().get("todos", "t1").unwrap().is_some());

    // Dropped, a suspended transaction writes nothing.
    let mut tx = db.begin();
    tx.delete("todos", "t1").unwrap();
    drop(tx.suspend());
    assert!(db.begin().get("todos", "t1").unwrap().is_some());

    // A suspended transaction that the database has moved on from is refused. It is not applied to
    // a tree it was not built on.
    let mut tx = db.begin();
    tx.insert("todos", "t2", json!({})).unwrap();
    let stale = tx.suspend();
    let mut tx = db.begin();
    tx.insert("todos", "t3", json!({})).unwrap();
    tx.commit().unwrap();
    assert!(matches!(db.resume(stale), Err(Error::Invalid(_))));
}

#[test]
fn a_store_in_memory_ends_up_as_one_on_disk_does() {
    let (mut disk, mut memory) = (open("memory-twin", "laptop"), Db::in_memory("laptop").unwrap());
    // Many commits, so slots are freed and reused.
    for db in [&mut disk, &mut memory] {
        for i in 0..300 {
            let mut tx = db.begin();
            tx.insert("todos", &format!("t{i:03}"), json!({ "title": format!("todo {i}"), "done": false }))
                .unwrap();
            if i % 3 == 0 {
                tx.delete("todos", &format!("t{:03}", i / 2)).unwrap();
            }
            tx.commit().unwrap();
        }
    }
    assert!(memory.root().is_some());
    assert_eq!(memory.root(), disk.root());
    let everything = Query::parse(&json!({})).unwrap();
    assert_eq!(
        memory.begin().query("todos", &everything).unwrap(),
        disk.begin().query("todos", &everything).unwrap()
    );
}

#[test]
fn collections_are_listed_by_name_whatever_they_hold() {
    let mut db = Db::in_memory("laptop").unwrap();
    assert_eq!(db.begin().collections().unwrap(), Vec::<String>::new());

    let mut tx = db.begin();
    // Names that sort differently as names than as the start of a key, and one inside another.
    for collection in ["todos", "a", "a.b", "a0", "lists"] {
        for i in 0..300 {
            tx.insert(collection, &format!("r{i:03}"), json!({ "n": i })).unwrap();
        }
    }
    tx.insert("emptied", "only", json!({})).unwrap();
    tx.delete("emptied", "only").unwrap();
    // A transaction sees its own writes.
    assert_eq!(tx.collections().unwrap(), ["a", "a.b", "a0", "emptied", "lists", "todos"]);
    tx.commit().unwrap();
    assert_eq!(db.begin().collections().unwrap(), ["a", "a.b", "a0", "emptied", "lists", "todos"]);
}

#[test]
fn stamps_say_which_write_each_field_holds() {
    let (mut laptop, mut phone) = (Db::in_memory("laptop").unwrap(), Db::in_memory("phone").unwrap());
    let mut tx = laptop.begin();
    tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false })).unwrap();
    tx.commit().unwrap();
    phone.merge_from(&mut laptop).unwrap();
    let mut tx = phone.begin();
    tx.update("todos", "t1", json!({ "done": true })).unwrap();
    tx.commit().unwrap();
    laptop.merge_from(&mut phone).unwrap();
    let stamps = laptop.begin().stamps("todos", "t1").unwrap().unwrap();
    assert_eq!(
        stamps,
        BTreeMap::from([("title".into(), stamp(1, "laptop")), ("done".into(), stamp(2, "phone"))])
    );

    let mut tx = laptop.begin();
    tx.delete("todos", "t1").unwrap();
    assert_eq!(tx.stamps("todos", "t1").unwrap(), None);
    assert_eq!(tx.stamps("todos", "missing").unwrap(), None);
}

#[test]
fn deleted_ids_are_listed_apart_from_queries() {
    let mut db = Db::in_memory("laptop").unwrap();
    let mut tx = db.begin();
    for i in 0..10 {
        tx.insert("todos", &format!("t{i}"), json!({ "n": i })).unwrap();
    }
    tx.insert("lists", "l1", json!({})).unwrap();
    tx.delete("lists", "l1").unwrap();
    for i in [1, 4, 7, 8] {
        tx.delete("todos", &format!("t{i}")).unwrap();
    }
    tx.commit().unwrap();

    let mut tx = db.begin();
    assert_eq!(tx.deleted_ids("todos", None).unwrap(), ["t1", "t4", "t7", "t8"]);
    assert_eq!(tx.deleted_ids("todos", Some(2)).unwrap(), ["t1", "t4"]);
    assert_eq!(tx.query("todos", &Query::default()).unwrap().len(), 6);
}

#[test]
fn a_database_opens_from_another_ones_bytes() {
    let mut db = open("bytes-source", "laptop");
    let mut tx = db.begin();
    for i in 0..500 {
        tx.insert("todos", &format!("t{i:03}"), json!({ "title": format!("todo {i}") }))
            .unwrap();
    }
    tx.commit().unwrap();

    let bytes = db.to_bytes().unwrap();
    assert_eq!(db.size_bytes().unwrap(), bytes.len() as u64);
    let mut copy = Db::from_bytes(bytes, "editor").unwrap();
    assert_eq!(copy.root(), db.root());
    copy.verify().unwrap();

    // The copy is a separate database. Writing to it leaves the source as it was.
    let mut tx = copy.begin();
    tx.update("todos", "t000", json!({ "title": "changed" })).unwrap();
    tx.commit().unwrap();
    assert_ne!(copy.root(), db.root());

    assert!(matches!(
        Db::from_bytes(b"not a database".to_vec(), "editor"),
        Err(starlingdb::Error::Damaged(_))
    ));
}

fn stamp(counter: u64, device: &str) -> Stamp {
    Stamp {
        counter,
        device: device.into(),
    }
}

/// A change to `items/a` that holds one field, as another store might send it.
fn change_of(field_name: &str, counter: u64, device: &str) -> Change {
    let field = Field {
        stamp: stamp(counter, device),
        value: json!(1),
    };
    Change {
        collection: "items".into(),
        id: "a".into(),
        record: encode(&Record::Live(BTreeMap::from([(field_name.to_owned(), field)]))),
    }
}

#[test]
fn a_merge_refuses_names_that_could_not_be_read_back() {
    let mut db = Db::in_memory("laptop").unwrap();
    for (field, device) in [("a b", "phone"), ("", "phone"), ("a\nb", "phone"), ("a", "my phone"), ("a", "")] {
        assert!(db.merge(&[change_of(field, 1, device)]).is_err(), "{field:?} from {device:?}");
    }
    assert!(decode("1.phone\n 1").is_err());
    assert!(decode("1.\na 1").is_err());
    assert_eq!(db.begin().state("items", "a").unwrap(), State::Absent);
}

#[test]
fn a_record_at_the_last_counter_refuses_updates() {
    let mut db = Db::in_memory("laptop").unwrap();
    db.merge(&[change_of("n", u64::MAX, "phone")]).unwrap();
    let mut tx = db.begin();
    assert!(matches!(tx.update("items", "a", json!({ "n": 2 })), Err(Error::Invalid(_))));
    assert_eq!(tx.get("items", "a").unwrap().unwrap()["n"], json!(1));
}

#[test]
fn a_diff_gives_each_differing_record_as_both_sides_hold_it() {
    let mut laptop = Db::in_memory("laptop").unwrap();
    let mut tx = laptop.begin();
    tx.insert("items", "a", json!({ "n": 1 })).unwrap();
    tx.insert("items", "b", json!({ "n": 1 })).unwrap();
    tx.insert("items", "same", json!({ "n": 1 })).unwrap();
    tx.commit().unwrap();
    let mut phone = Db::in_memory("phone").unwrap();
    phone.merge_from(&mut laptop).unwrap();
    assert_eq!(laptop.diff(&mut phone).unwrap(), []);

    let mut tx = laptop.begin();
    tx.update("items", "a", json!({ "n": 2 })).unwrap();
    tx.insert("items", "c", json!({ "n": 1 })).unwrap();
    tx.commit().unwrap();
    let mut tx = phone.begin();
    tx.delete("items", "b").unwrap();
    tx.commit().unwrap();

    let live = |counter, value: i32| {
        let stamp = Stamp {
            counter,
            device: "laptop".into(),
        };
        Some(encode(&Record::Live(BTreeMap::from([(
            "n".to_owned(),
            Field {
                stamp,
                value: json!(value),
            },
        )]))))
    };
    let diff = |id: &str, before, after| RecordDiff {
        collection: "items".into(),
        id: id.into(),
        before,
        after,
    };
    assert_eq!(
        laptop.diff(&mut phone).unwrap(),
        [
            diff("a", live(2, 2), live(1, 1)),
            diff("b", live(1, 1), Some(encode(&Record::Deleted))),
            diff("c", live(1, 1), None)
        ]
    );
    // Neither store was changed by being compared.
    assert_eq!(phone.begin().state("items", "c").unwrap(), State::Absent);
}

#[test]
fn conflicts_lists_the_edits_a_merge_drops() {
    let mut main = Db::in_memory("main").unwrap();
    let mut tx = main.begin();
    tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false })).unwrap();
    tx.insert("todos", "t2", json!({ "title": "Ship", "done": false })).unwrap();
    tx.insert("todos", "t3", json!({ "title": "Book flights" })).unwrap();
    tx.commit().unwrap();
    let mut base = Db::from_bytes(main.to_bytes().unwrap(), "base").unwrap();
    let mut agent = Db::from_bytes(main.to_bytes().unwrap(), "agent").unwrap();

    let mut tx = agent.begin();
    tx.update("todos", "t1", json!({ "title": "Buy oat milk" })).unwrap();
    tx.update("todos", "t2", json!({ "done": true })).unwrap();
    tx.update("todos", "t3", json!({ "title": "Book trains" })).unwrap();
    tx.insert("todos", "n1", json!({ "title": "From the agent" })).unwrap();
    tx.commit().unwrap();
    let mut tx = main.begin();
    tx.update("todos", "t1", json!({ "title": "Buy soy milk" })).unwrap(); // the same field, another value
    tx.update("todos", "t2", json!({ "done": true })).unwrap(); // the same field, the same value
    tx.delete("todos", "t3").unwrap(); // the deletion wins over the agent's edit
    tx.insert("todos", "n1", json!({ "title": "From a person" })).unwrap(); // new on both sides
    tx.commit().unwrap();

    let conflicts = main.conflicts(&mut agent, &mut base).unwrap();
    let [n1, t1, t3] = conflicts.as_slice() else {
        panic!("{conflicts:#?}");
    };
    let Conflict::Field { id, base: None, .. } = n1 else {
        panic!("{n1:?}")
    };
    assert_eq!(id, "n1");
    let Conflict::Field {
        id,
        field,
        base,
        ours,
        theirs,
        kept,
        ..
    } = t1
    else {
        panic!("{t1:?}")
    };
    assert_eq!((id.as_str(), field.as_str()), ("t1", "title"));
    assert_eq!(
        (base, ours, theirs),
        (&Some(json!("Buy milk")), &json!("Buy soy milk"), &json!("Buy oat milk"))
    );
    assert_eq!(
        t3,
        &Conflict::Deleted {
            collection: "todos".into(),
            id: "t3".into(),
            deleted_by: Side::Ours,
            dropped: BTreeMap::from([("title".to_owned(), json!("Book trains"))]),
        }
    );

    // The merge keeps the side that `kept` names.
    let kept = match kept {
        Side::Ours => ours,
        Side::Theirs => theirs,
    };
    main.merge_from(&mut agent).unwrap();
    let State::Live(values) = main.begin().state("todos", "t1").unwrap() else {
        panic!()
    };
    assert_eq!(&values["title"], kept);
    assert_eq!(main.begin().deleted_count("todos").unwrap(), 1);
}
