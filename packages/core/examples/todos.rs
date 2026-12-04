// The API in one sitting: two devices write, query, merge and sync. Run with `cargo run --example todos`.
use serde_json::json;
use starlingdb::{Db, Filter, Query, Result, State};

fn main() -> Result<()> {
    let dir = std::env::temp_dir().join("starlingdb-example");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;

    // Each copy of the data is one file, opened under a device name that is unique to it.
    let mut laptop = Db::open(dir.join("laptop.starling"), "laptop")?;
    let mut phone = Db::open(dir.join("phone.starling"), "phone")?;

    // ---- writes: a transaction is one commit, and reads its own writes ----
    let mut tx = laptop.begin();
    tx.insert(
        "todos",
        "t1",
        json!({ "title": "Buy milk", "list": "home", "done": false, "due": "2026-12-01" }),
    )?;
    tx.insert(
        "todos",
        "t2",
        json!({ "title": "Ship the release", "list": "work", "done": false, "due": "2026-11-28" }),
    )?;
    tx.insert(
        "todos",
        "t3",
        json!({ "title": "Book flights", "list": "home", "done": true, "due": "2026-11-20" }),
    )?;
    tx.update("todos", "t2", json!({ "due": "2026-11-30" }))?;
    tx.commit()?;

    // ---- queries: plain data ----
    let mut tx = laptop.begin();

    let open_at_home = tx.query("todos", &Query::parse(&json!({ "where": { "list": "home", "done": false } }))?)?;
    println!("open at home: {:?}", titles(&open_at_home));

    // Ranges, any-of, ordering and a limit.
    let due_soon = tx.query(
        "todos",
        &Query::parse(&json!({
            "where": [
                { "done": false, "due": { "gte": "2026-11-27", "lt": "2026-12-01" } },
                { "list": "home", "done": true },
            ],
            "orderBy": { "field": "due", "direction": "desc" },
            "limit": 10,
        }))?,
    )?;
    println!("due soon or done at home: {:?}", titles(&due_soon));

    let open_by_list = tx.count_by("todos", "list", Some(&Filter::parse(&json!({ "done": false }))?))?;
    println!("open todos by list: {open_by_list:?}");

    println!("t1: {:?}", tx.get("todos", "t1")?);
    drop(tx);

    // ---- merging: the phone takes the laptop's records, then both edit offline ----
    phone.merge_from(&mut laptop)?;
    assert_eq!(phone.root(), laptop.root()); // equal roots: the same records

    let mut tx = laptop.begin();
    tx.update("todos", "t1", json!({ "title": "Buy oat milk" }))?;
    tx.delete("todos", "t3")?;
    tx.commit()?;

    let mut tx = phone.begin();
    tx.update("todos", "t1", json!({ "done": true }))?; // the same record: one of the two edits is kept
    tx.update("todos", "t3", json!({ "title": "Book trains" }))?; // a record the laptop deleted
    tx.insert("todos", "t4", json!({ "title": "Call Sam", "list": "home", "done": false }))?;
    tx.commit()?;

    // Merge both ways, in either order: both end with the same records.
    laptop.merge_from(&mut phone)?;
    let changed = phone.merge_from(&mut laptop)?; // what to read again on the phone
    println!(
        "the merge changed: {:?}",
        changed.iter().map(|record| &record.id).collect::<Vec<_>>()
    );
    assert_eq!(phone.root(), laptop.root());

    let mut tx = phone.begin();
    println!("t1 after merging: {:?}", tx.get("todos", "t1")?); // the phone's record, whole
    assert_eq!(tx.state("todos", "t3")?, State::Deleted); // the deletion won
    drop(tx);

    // ---- syncing without the other file: requests and answers, to send however you like ----
    let mut tx = laptop.begin();
    tx.update("todos", "t4", json!({ "done": true }))?;
    tx.commit()?;

    // The phone asks and the laptop answers. Each request and answer is plain data with a JSON
    // form, so the two can be on different machines.
    let synced = phone.sync_with(|request| laptop.answer_sync(request))?;
    println!(
        "the sync changed: {:?}",
        synced.changed.iter().map(|record| &record.id).collect::<Vec<_>>()
    );
    assert_eq!(phone.root(), laptop.root());

    laptop.close()?;
    phone.close()
}

fn titles(found: &[starlingdb::Found]) -> Vec<&str> {
    found.iter().filter_map(|record| record.values.get("title")?.as_str()).collect()
}
