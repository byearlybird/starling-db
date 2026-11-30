// Times the database's everyday operations on small JSON records, as JSON on stdout:
//   cargo run --release --example bench_crud <records> <dir>
//
// Use it to compare two builds. Both must be from the build that named bookmarks, or later.
use std::time::Instant;

use serde_json::json;
use starlingdb::{Db, Query, Result};

const SMALL_COMMITS: u64 = 1000;
const GETS: u64 = 10_000;

fn id_of(i: u64) -> String {
    format!("t{i:08}")
}

fn values_of(i: u64, version: u64) -> serde_json::Value {
    json!({ "title": format!("todo {i} v{version}"), "done": i.is_multiple_of(3), "list": format!("list{}", i % 20), "notes": "x".repeat(60) })
}

fn open(dir: &str, name: &str, device: &str) -> Result<Db> {
    let path = format!("{dir}/{name}.db");
    let _ = std::fs::remove_file(&path);
    Db::open(path, device)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [records, dir] = args.as_slice() else {
        eprintln!("usage: bench_crud <records> <dir>");
        std::process::exit(2);
    };
    let record_count: u64 = records.parse().expect("records is a number");
    let mut seed: u64 = 1;
    let mut random_index = || {
        seed = seed * 48271 % 2147483647;
        seed % record_count
    };
    let time = |run: &mut dyn FnMut() -> Result<()>| -> Result<f64> {
        let start = Instant::now();
        run()?;
        Ok((start.elapsed().as_secs_f64() * 100_000.0).round() / 100.0)
    };

    let mut db = open(dir, "crud", "laptop")?;
    let load_ms = time(&mut || {
        let mut tx = db.begin();
        for i in 0..record_count {
            tx.insert("todos", &id_of(i), values_of(i, 0))?;
        }
        tx.commit()
    })?;
    // One commit each, as an app writes.
    let insert_ms = time(&mut || {
        for i in record_count..record_count + SMALL_COMMITS {
            let mut tx = db.begin();
            tx.insert("todos", &id_of(i), values_of(i, 0))?;
            tx.commit()?;
        }
        Ok(())
    })?;
    let update_ms = time(&mut || {
        for version in 1..=SMALL_COMMITS {
            let mut tx = db.begin();
            tx.update(
                "todos",
                &id_of(random_index()),
                json!({ "title": format!("renamed {version}"), "done": true }),
            )?;
            tx.commit()?;
        }
        Ok(())
    })?;
    let delete_ms = time(&mut || {
        for i in record_count..record_count + SMALL_COMMITS {
            let mut tx = db.begin();
            tx.delete("todos", &id_of(i))?;
            tx.commit()?;
        }
        Ok(())
    })?;
    let get_ms = time(&mut || {
        let mut tx = db.begin();
        for _ in 0..GETS {
            tx.get("todos", &id_of(random_index()))?;
        }
        Ok(())
    })?;
    let filter = Query::parse(&json!({ "where": { "list": "list7", "done": false } }))?;
    let query_ms = time(&mut || db.begin().query("todos", &filter).map(drop))?;
    let sorted = Query::parse(&json!({ "orderBy": { "field": "title" }, "limit": 50 }))?;
    let sorted_ms = time(&mut || db.begin().query("todos", &sorted).map(drop))?;
    let count_ms = time(&mut || db.begin().count("todos", &filter).map(drop))?;

    // The two merges, each bringing a copy 1,000 changed records.
    let mut by_file = open(dir, "crud-by-file", "phone")?;
    let mut by_changes = open(dir, "crud-by-changes", "tablet")?;
    by_file.merge_from(&mut db)?;
    by_changes.merge(&db.changes_since_bookmark("tablet")?)?;
    db.bookmark("tablet")?;
    let mut tx = db.begin();
    for version in 0..SMALL_COMMITS {
        tx.update("todos", &id_of(random_index()), json!({ "title": format!("changed {version}") }))?;
    }
    tx.commit()?;
    let merge_from_ms = time(&mut || by_file.merge_from(&mut db).map(drop))?;
    let mut changes = Vec::new();
    let changes_ms = time(&mut || {
        changes = db.changes_since_bookmark("tablet")?;
        Ok(())
    })?;
    let merge_ms = time(&mut || by_changes.merge(&changes).map(drop))?;
    let bookmark_ms = time(&mut || db.bookmark("tablet"))?;
    assert_eq!(by_file.root(), db.root());
    assert_eq!(by_changes.root(), db.root());

    println!(
        "{}",
        json!({
            "loadMs": load_ms, "insertMs": insert_ms, "updateMs": update_ms, "deleteMs": delete_ms, "getMs": get_ms,
            "queryMs": query_ms, "sortedMs": sorted_ms, "countMs": count_ms,
            "mergeFromMs": merge_from_ms, "changesMs": changes_ms, "mergeMs": merge_ms, "bookmarkMs": bookmark_ms,
        })
    );
    Ok(())
}
