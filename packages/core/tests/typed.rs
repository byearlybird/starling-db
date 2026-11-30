// Native only: the browser build has tests/web.rs.
#![cfg(not(target_arch = "wasm32"))]

use serde::{Deserialize, Serialize};
use serde_json::json;
use starlingdb::typed::Collection;
use starlingdb::{Db, Error, Scalar};

#[derive(Debug, PartialEq, Serialize, Deserialize, Collection)]
#[collection("todos")]
struct Todo {
    title: String,
    done: bool,
    priority: u32,
    due: Option<String>,
    tags: Vec<String>,
    #[serde(rename = "listID", default)]
    list_id: Option<String>,
}

fn open(name: &str) -> Db {
    let dir = std::env::temp_dir().join(format!("starlingdb-typed-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    Db::open(path, "laptop").unwrap()
}

fn todo(title: &str, done: bool, priority: u32, due: Option<&str>) -> Todo {
    Todo {
        title: title.into(),
        done,
        priority,
        due: due.map(str::to_string),
        tags: vec![],
        list_id: None,
    }
}

fn todos(name: &str) -> Db {
    let mut db = open(name);
    let mut tx = db.begin();
    todo("Buy milk", false, 1, Some("2026-12-01")).insert(&mut tx, "a").unwrap();
    todo("Ship", false, 3, Some("2026-11-28")).insert(&mut tx, "b").unwrap();
    todo("Book flights", true, 2, Some("2026-11-20")).insert(&mut tx, "c").unwrap();
    todo("Someday", false, 2, None).insert(&mut tx, "d").unwrap();
    tx.commit().unwrap();
    db
}

fn ids(found: Vec<(String, Todo)>) -> Vec<String> {
    found.into_iter().map(|(id, _)| id).collect()
}

#[test]
fn a_record_comes_back_as_the_struct_it_went_in_as() {
    let mut db = todos("round-trip.starling");
    let mut tx = db.begin();
    assert_eq!(
        Todo::get(&mut tx, "a").unwrap(),
        Some(todo("Buy milk", false, 1, Some("2026-12-01")))
    );
    assert_eq!(Todo::get(&mut tx, "missing").unwrap(), None);
    Todo::delete(&mut tx, "a").unwrap();
    assert_eq!(Todo::get(&mut tx, "a").unwrap(), None);
}

#[test]
fn an_update_sets_only_the_fields_it_names() {
    let mut db = todos("update.starling");
    let mut tx = db.begin();
    let sets = [
        Todo::done().set(true),
        Todo::due().set(None),
        Todo::tags().set(vec!["home".to_string()]),
    ];
    Todo::update(&mut tx, "a", sets).unwrap();
    let expected = Todo {
        tags: vec!["home".into()],
        ..todo("Buy milk", true, 1, None)
    };
    assert_eq!(Todo::get(&mut tx, "a").unwrap(), Some(expected));
}

#[test]
fn queries_filter_order_and_limit_by_typed_fields() {
    let mut db = todos("query.starling");
    let mut tx = db.begin();

    let open = Todo::select().filter(Todo::done().eq(false)).run(&mut tx).unwrap();
    assert_eq!(ids(open), ["a", "b", "d"]);

    let due_soon = Todo::done()
        .eq(false)
        .and(Todo::due().gte("2026-11-27"))
        .and(Todo::due().lt("2026-12-01"));
    assert_eq!(ids(Todo::select().filter(due_soon).run(&mut tx).unwrap()), ["b"]);

    let either = Todo::title().eq("Ship").or(Todo::priority().lte(1u32));
    assert_eq!(ids(Todo::select().filter(either).run(&mut tx).unwrap()), ["a", "b"]);

    assert_eq!(ids(Todo::select().filter(Todo::due().is_null()).run(&mut tx).unwrap()), ["d"]);

    let not_urgent = Todo::priority().ne(3u32).and(Todo::title().is_in(["Ship", "Someday", "Buy milk"]));
    assert_eq!(ids(Todo::select().filter(not_urgent).run(&mut tx).unwrap()), ["a", "d"]);
    assert_eq!(
        ids(Todo::select().filter(Todo::title().starts_with("B")).run(&mut tx).unwrap()),
        ["a", "c"]
    );
    assert_eq!(
        ids(Todo::select().filter(Todo::due().starts_with("2026-11")).run(&mut tx).unwrap()),
        ["b", "c"]
    );
    assert_eq!(
        ids(Todo::select().filter(Todo::title().ends_with("milk")).run(&mut tx).unwrap()),
        ["a"]
    );
    assert_eq!(
        ids(Todo::select().filter(Todo::title().includes("y m")).run(&mut tx).unwrap()),
        ["a"]
    );
    Todo::update(&mut tx, "b", [Todo::tags().set(vec!["home".to_string(), "errand".to_string()])]).unwrap();
    assert_eq!(
        ids(Todo::select().filter(Todo::tags().contains("errand")).run(&mut tx).unwrap()),
        ["b"]
    );

    // Null is a value, and sorts before every string: last when descending.
    let by_due = Todo::select().order_by(Todo::due().desc()).limit(2).run(&mut tx).unwrap();
    assert_eq!(ids(by_due), ["a", "b"]);
    let by_priority = Todo::select().order_by(Todo::priority().asc()).run(&mut tx).unwrap();
    assert_eq!(ids(by_priority), ["a", "c", "d", "b"]);
    let by_priority_then_title = Todo::select().order_by(Todo::priority().desc()).then_by(Todo::title().desc());
    assert_eq!(ids(by_priority_then_title.run(&mut tx).unwrap()), ["b", "d", "c", "a"]);
    // "d" holds null in due, which is a value, so it stays and sorts before "c".
    let by_priority_then_due = Todo::select().order_by(Todo::priority().asc()).then_by(Todo::due().asc());
    assert_eq!(ids(by_priority_then_due.run(&mut tx).unwrap()), ["a", "d", "c", "b"]);

    let second_page = Todo::select().order_by(Todo::priority().asc()).offset(2).limit(2);
    assert_eq!(ids(second_page.run(&mut tx).unwrap()), ["d", "b"]);
    assert_eq!(second_page.count(&mut tx).unwrap(), 4);
}

#[test]
fn a_field_is_queried_and_set_under_the_name_serde_stores_it_by() {
    let mut db = todos("renamed.starling");
    let mut tx = db.begin();
    Todo::update(&mut tx, "b", [Todo::list_id().set("work".to_string())]).unwrap();
    assert_eq!(tx.get("todos", "b").unwrap().unwrap()["listID"], "work");
    assert_eq!(ids(Todo::select().filter(Todo::list_id().eq("work")).run(&mut tx).unwrap()), ["b"]);
}

#[test]
fn counts_group_by_a_typed_field() {
    let mut db = todos("count.starling");
    let mut tx = db.begin();
    let counts = Todo::count_by(&mut tx, Todo::priority(), Some(Todo::done().eq(false))).unwrap();
    let counts: Vec<_> = counts.into_iter().collect();
    assert_eq!(
        counts,
        [
            (Some(Scalar::Number(1.0)), 1),
            (Some(Scalar::Number(2.0)), 1),
            (Some(Scalar::Number(3.0)), 1)
        ]
    );
}

#[test]
fn a_stored_record_that_does_not_fit_the_struct_fails_the_read_and_names_itself() {
    let mut db = todos("misfit.starling");
    let mut tx = db.begin();
    tx.insert("todos", "odd", json!({ "title": "From other code", "done": "no" }))
        .unwrap();

    let Err(Error::Invalid(message)) = Todo::get(&mut tx, "odd") else {
        panic!("a record that does not fit was read");
    };
    assert!(message.contains("todos/odd"), "{message}");
    assert!(Todo::select().run(&mut tx).is_err());
    assert_eq!(
        ids(Todo::select().filter(Todo::done().eq(false)).run(&mut tx).unwrap()),
        ["a", "b", "d"]
    );
}
