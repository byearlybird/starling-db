// The code of the Rust "Records and queries" page. The documentation site shows the regions, and
// `cargo test` builds it. Run with `cargo run --example guide_records`.
use serde::{Deserialize, Serialize};
use serde_json::json;
use starlingdb::typed::Collection;
use starlingdb::{Db, Query, Result, State};
use uuid::Uuid;

// #region record
#[derive(Debug, Serialize, Deserialize, Collection)]
#[collection("todos")]
struct Todo {
    title: String,
    done: bool,
    priority: u32,
    due: Option<String>,
    tags: Vec<String>,
}
// #endregion

fn todo(title: &str, priority: u32, tags: &[&str]) -> Todo {
    Todo {
        title: title.into(),
        done: false,
        priority,
        due: None,
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
    }
}

fn main() -> Result<()> {
    let mut db = Db::in_memory("laptop")?;

    // #region ids
    let mut tx = db.begin();
    // A random ID for an ordinary record.
    tx.insert("lists", &Uuid::new_v4().to_string(), json!({ "name": "Groceries" }))?;

    // A fixed ID for a record that every copy must share.
    tx.insert("lists", "home", json!({ "name": "Home" }))?;
    // #endregion

    // #region writes
    let id = Uuid::new_v4().to_string();
    todo("Buy milk", 2, &["home"]).insert(&mut tx, &id)?;
    todo("Ship", 3, &[]).insert(&mut tx, &Uuid::new_v4().to_string())?;
    Todo::update(&mut tx, &id, [Todo::done().set(true), Todo::due().set("2026-12-01".to_string())])?;
    Todo::delete(&mut tx, &id)?;
    tx.commit()?; // saves all four writes together
    // #endregion

    // #region state
    let mut tx = db.begin();
    assert!(Todo::get(&mut tx, &id)?.is_none()); // None, because the record was deleted
    assert_eq!(tx.state("todos", &id)?, State::Deleted);
    // #endregion

    // #region where
    let urgent = Todo::done().eq(false).and(Todo::priority().gte(2u32));
    let urgent_or_due = urgent.or(Todo::due().lt("2026-12-01"));
    let found: Vec<(String, Todo)> = Todo::select().filter(urgent_or_due).run(&mut tx)?;

    Todo::select().filter(Todo::priority().is_in([1u32, 2])).run(&mut tx)?;
    Todo::select().filter(Todo::done().ne(true)).run(&mut tx)?;
    Todo::select().filter(Todo::title().starts_with("Buy")).run(&mut tx)?;
    Todo::select().filter(Todo::title().includes("milk")).run(&mut tx)?;
    Todo::select().filter(Todo::tags().contains("home")).run(&mut tx)?;
    Todo::select().filter(Todo::due().is_null()).run(&mut tx)?;
    // #endregion
    println!("{found:?}");

    // #region order
    let not_done = || Todo::select().filter(Todo::done().eq(false)).order_by(Todo::due().desc());
    let second_page = not_done().offset(25).limit(25).run(&mut tx)?;
    let total = not_done().count(&mut tx)?; // all matches, ignoring offset and limit

    Todo::select()
        .order_by(Todo::priority().desc())
        .then_by(Todo::due().asc())
        .run(&mut tx)?;
    // #endregion
    println!("{second_page:?} of {total}");

    // #region count_by
    let by_priority = Todo::count_by(&mut tx, Todo::priority(), Some(Todo::done().eq(false)))?;
    // #endregion
    println!("{by_priority:?}");
    drop(tx);

    // #region json
    let mut tx = db.begin();
    tx.update("lists", "home", json!({ "name": "At home" }))?;
    let lists = tx.query("lists", &Query::parse(&json!({ "where": { "name": { "startsWith": "At" } } }))?)?;
    tx.commit()?;
    // #endregion
    println!("{lists:?}");

    db.close()
}
