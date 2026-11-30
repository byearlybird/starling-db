// The Rust quickstart's code. The documentation site shows the regions, and `cargo test` builds it.
// Run with `cargo run --example guide_quickstart`.
// #region record
use serde::{Deserialize, Serialize};
use starlingdb::typed::Collection;
use starlingdb::{Db, Result};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize, Collection)]
#[collection("todos")]
struct Todo {
    title: String,
    done: bool,
    due: Option<String>,
}
// #endregion

fn main() -> Result<()> {
    let dir = std::env::temp_dir().join("starlingdb-guide-quickstart");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;

    // #region open
    // The path is the file. "laptop" is the device name of this copy.
    let mut laptop = Db::open(dir.join("laptop.starling"), "laptop")?;
    // #endregion

    // #region write
    let mut tx = laptop.begin();
    let milk = Todo {
        title: "Buy milk".into(),
        done: false,
        due: Some("2026-12-01".into()),
    };
    let id = Uuid::new_v4().to_string(); // a random ID, so no other copy creates the same one
    milk.insert(&mut tx, &id)?;
    Todo::update(&mut tx, &id, [Todo::done().set(true)])?; // changes only `done`
    tx.commit()?;
    // #endregion

    // #region read
    let mut tx = laptop.begin();
    let todo: Option<Todo> = Todo::get(&mut tx, &id)?;
    let done: Vec<(String, Todo)> = Todo::select()
        .filter(Todo::done().eq(true))
        .order_by(Todo::title().asc())
        .run(&mut tx)?;
    drop(tx);
    // #endregion
    println!("{todo:?}, {done:?}");

    // #region merge
    let mut phone = Db::open(dir.join("phone.starling"), "phone")?;
    phone.merge_from(&mut laptop)?;
    assert_eq!(phone.root(), laptop.root()); // both hold the same records
    // #endregion

    laptop.close()?;
    phone.close()
}
