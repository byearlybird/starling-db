// The same records and the same queries on starlingdb and on SQLite, timed:
//   cargo run --release --example bench_queries [records]
//
// SQLite holds the records as an app without starlingdb might: one table of JSON text, keyed by
// collection and ID. Queries go through SQLite's JSON functions. SQLite runs in its default
// rollback-journal mode with synchronous=FULL. It uses no write-ahead log, because starlingdb has
// none. Both sides return parsed JSON objects. The bench compares every query's results before
// timing it.
use std::time::Instant;

use rusqlite::{Connection, params_from_iter, types::Value as SqlValue};
use serde_json::{Value as Json, json};
use starlingdb::{Db, Filter, Query, Result, Values};

const RUNS: usize = 30;
const LIST_COUNT: u64 = 20;
const WRITE_COUNT: u64 = 1000;

/// A field's type in starlingdb's sort order, or NULL when the field holds no single value.
fn rank(field: &str) -> String {
    format!(
        "CASE json_type(value, '$.\"{field}\"') WHEN 'null' THEN 0 WHEN 'false' THEN 1 WHEN 'true' THEN 2 \
         WHEN 'integer' THEN 3 WHEN 'real' THEN 3 WHEN 'text' THEN 4 END"
    )
}

fn value(field: &str) -> String {
    format!("json_extract(value, '$.\"{field}\"')")
}

fn text_is(field: &str) -> String {
    format!("({} = 4 AND {} = ?)", rank(field), value(field))
}

fn bool_is(field: &str, wanted: bool) -> String {
    format!("{} = {}", rank(field), if wanted { 2 } else { 1 })
}

fn select(condition: Option<&str>, order: &str, limit: bool) -> String {
    let filter = condition.map_or(String::new(), |condition| format!(" AND {condition}"));
    let limit = if limit { " LIMIT ?" } else { "" };
    format!("SELECT id, value FROM records WHERE collection = 'todos'{filter} ORDER BY {order}{limit}")
}

fn sql_rows(sqlite: &Connection, sql: &str, params: &[SqlValue]) -> Vec<(String, Values)> {
    let mut statement = sqlite.prepare_cached(sql).expect("the SQL compiles");
    let rows = statement
        .query_map(params_from_iter(params), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .expect("the query runs");
    rows.map(|row| {
        let (id, value) = row.expect("a row");
        (id, serde_json::from_str(&value).expect("records are JSON objects"))
    })
    .collect()
}

/// The median of `RUNS` runs, in milliseconds.
fn time(mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[RUNS / 2]
}

fn main() -> Result<()> {
    let record_count: u64 = std::env::args()
        .nth(1)
        .map_or(10_000, |count| count.parse().expect("records is a number"));
    let dir = std::env::temp_dir().join(format!("starlingdb-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;

    let mut seed: u64 = 1;
    let mut random = |below: u64| {
        seed = seed * 48271 % 2147483647;
        seed % below
    };
    let id_of = |i: u64| format!("{i:07}");
    let records: Vec<(String, Json)> = (0..record_count)
        .map(|i| {
            let todo = json!({
                "title": format!("todo {i}"),
                "list": format!("list-{:02}", random(LIST_COUNT)),
                "done": random(4) == 0,
                "due": format!("2026-{:02}-{:02}", 1 + random(12), 1 + random(28)),
                "createdAt": 1_700_000_000_000u64 + random(1_000_000_000),
                "body": "x".repeat(60),
            });
            (id_of(i), todo)
        })
        .collect();

    let mut db = Db::open(dir.join("bench.starling"), "bench")?;
    let start = Instant::now();
    let mut tx = db.begin();
    for (id, todo) in &records {
        tx.insert("todos", id, todo.clone())?;
    }
    tx.commit()?;
    let starlingdb_load_ms = start.elapsed().as_secs_f64() * 1000.0;

    let mut sqlite = Connection::open(dir.join("bench.sqlite")).expect("SQLite opens");
    sqlite
        .execute_batch(
            "PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;
             CREATE TABLE records (collection TEXT NOT NULL, id TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY (collection, id)) STRICT, WITHOUT ROWID;",
        )
        .expect("the schema is created");
    let start = Instant::now();
    let insert = sqlite.transaction().expect("a transaction");
    for (id, todo) in &records {
        insert
            .execute("INSERT INTO records VALUES ('todos', ?, ?)", (id, todo.to_string()))
            .expect("the insert runs");
    }
    insert.commit().expect("the commit");
    let sqlite_load_ms = start.elapsed().as_secs_f64() * 1000.0;

    let text = |value: &str| SqlValue::Text(value.into());
    let due_range = format!(
        "({r} = 4 AND {v} >= ?) AND ({r} = 4 AND {v} < ?)",
        r = rank("due"),
        v = value("due")
    );
    let created_order = format!("{r}, {v}, id", r = rank("createdAt"), v = value("createdAt"));
    let created_desc = format!("{r} DESC, {v} DESC, id DESC", r = rank("createdAt"), v = value("createdAt"));
    let has_created = format!("{} IS NOT NULL", rank("createdAt"));

    // Each query as starlingdb reads it, and as the SQL and parameters that ask SQLite the same.
    let queries: Vec<(&str, Json, String, Vec<SqlValue>)> = vec![
        ("every record", json!({}), select(None, "id", false), vec![]),
        (
            "first 25 by ID",
            json!({ "limit": 25 }),
            select(None, "id", true),
            vec![SqlValue::Integer(25)],
        ),
        (
            "one list (1 in 20)",
            json!({ "where": { "list": "list-07" } }),
            select(Some(&text_is("list")), "id", false),
            vec![text("list-07")],
        ),
        (
            "list, not done, due in a month",
            json!({ "where": { "list": "list-07", "done": false, "due": { "gte": "2026-11-01", "lt": "2026-12-01" } } }),
            select(
                Some(&format!("({} AND {} AND {due_range})", text_is("list"), bool_is("done", false))),
                "id",
                false,
            ),
            vec![text("list-07"), text("2026-11-01"), text("2026-12-01")],
        ),
        (
            "either of two lists",
            json!({ "where": [{ "list": "list-03" }, { "list": "list-11" }] }),
            select(Some(&format!("({} OR {})", text_is("list"), text_is("list"))), "id", false),
            vec![text("list-03"), text("list-11")],
        ),
        (
            "newest 25",
            json!({ "orderBy": { "field": "createdAt", "direction": "desc" }, "limit": 25 }),
            select(Some(&has_created), &created_desc, true),
            vec![SqlValue::Integer(25)],
        ),
        (
            "newest 25 not done in one list",
            json!({ "where": { "list": "list-07", "done": false }, "orderBy": { "field": "createdAt", "direction": "desc" }, "limit": 25 }),
            select(
                Some(&format!("({} AND {}) AND {has_created}", text_is("list"), bool_is("done", false))),
                &created_desc,
                true,
            ),
            vec![text("list-07"), SqlValue::Integer(25)],
        ),
        (
            "every record, oldest first",
            json!({ "orderBy": { "field": "createdAt" } }),
            select(Some(&has_created), &created_order, false),
            vec![],
        ),
    ];

    println!("| {record_count} records | starlingdb | SQLite (rollback journal, synchronous=FULL) | rows |");
    println!("| --- | ---: | ---: | ---: |");
    println!("| load in one commit | {starlingdb_load_ms:.2} ms | {sqlite_load_ms:.2} ms | {record_count} |");

    for (name, query, sql, params) in &queries {
        let query = Query::parse(query)?;
        let ours: Vec<(String, Values)> = db
            .begin()
            .query("todos", &query)?
            .into_iter()
            .map(|found| (found.id, found.values))
            .collect();
        assert_eq!(ours, sql_rows(&sqlite, sql, params), "{name}: the two disagree");
        let starlingdb_ms = time(|| drop(db.begin().query("todos", &query).expect("the query runs")));
        let sqlite_ms = time(|| drop(sql_rows(&sqlite, sql, params)));
        println!("| {name} | {starlingdb_ms:.3} ms | {sqlite_ms:.3} ms | {} |", ours.len());
    }

    // Counting by a field: SQLite groups in SQL and reads no records.
    let not_done = Filter::parse(&json!({ "done": false }))?;
    let count_sql = format!(
        "SELECT CASE WHEN {r} IS NULL THEN NULL ELSE value -> '$.\"list\"' END AS key, COUNT(*) AS count \
         FROM records WHERE collection = 'todos' AND {done} GROUP BY key",
        r = rank("list"),
        done = bool_is("done", false)
    );
    let sql_counts = |sqlite: &Connection| -> Vec<(Option<String>, usize)> {
        let mut statement = sqlite.prepare_cached(&count_sql).expect("the SQL compiles");
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("the query runs");
        rows.map(|row| row.expect("a row")).collect()
    };
    let groups = db.begin().count_by("todos", "list", Some(&not_done))?;
    assert_eq!(
        groups.values().sum::<usize>(),
        sql_counts(&sqlite).iter().map(|(_, count)| count).sum::<usize>()
    );
    let starlingdb_ms = time(|| drop(db.begin().count_by("todos", "list", Some(&not_done)).expect("the count runs")));
    let sqlite_ms = time(|| drop(sql_counts(&sqlite)));
    println!(
        "| count not done, by list | {starlingdb_ms:.3} ms | {sqlite_ms:.3} ms | {} groups |",
        groups.len()
    );

    // Reads by ID.
    const GET_COUNT: u64 = 10_000;
    let ids: Vec<String> = (0..GET_COUNT).map(|_| id_of(random(record_count))).collect();
    let starlingdb_ms = time(|| {
        let mut tx = db.begin();
        for id in &ids {
            tx.get("todos", id).expect("the get runs").expect("the record exists");
        }
    });
    let sqlite_ms = time(|| {
        let mut statement = sqlite
            .prepare_cached("SELECT value FROM records WHERE collection = 'todos' AND id = ?")
            .expect("the SQL compiles");
        for id in &ids {
            let value: String = statement.query_row([id], |row| row.get(0)).expect("the record exists");
            let _: Values = serde_json::from_str(&value).expect("records are JSON objects");
        }
    });
    println!("| {GET_COUNT} gets by ID | {starlingdb_ms:.2} ms | {sqlite_ms:.2} ms | {GET_COUNT} |");

    // Writes one record per commit, as an app makes them, so each write waits for the disk. Timed
    // once, because running them again would write different records.
    let new_ids: Vec<String> = (record_count..record_count + WRITE_COUNT).map(id_of).collect();
    let todo = json!({ "title": "new", "list": "list-00", "done": false, "body": "x".repeat(60) });
    let once = |run: &mut dyn FnMut()| {
        let start = Instant::now();
        run();
        start.elapsed().as_secs_f64() * 1000.0
    };
    let starlingdb_ms = once(&mut || {
        for id in &new_ids {
            let mut tx = db.begin();
            tx.insert("todos", id, todo.clone()).expect("the insert runs");
            tx.commit().expect("the commit");
        }
    });
    let sqlite_ms = once(&mut || {
        for id in &new_ids {
            sqlite
                .prepare_cached("INSERT INTO records VALUES ('todos', ?, ?)")
                .expect("the SQL compiles")
                .execute((id, todo.to_string()))
                .expect("the insert runs");
        }
    });
    println!("| {WRITE_COUNT} inserts, a commit each | {starlingdb_ms:.2} ms | {sqlite_ms:.2} ms | {WRITE_COUNT} |");

    let updated_ids: Vec<String> = (0..WRITE_COUNT).map(|_| id_of(random(record_count))).collect();
    let starlingdb_ms = once(&mut || {
        for (version, id) in updated_ids.iter().enumerate() {
            let mut tx = db.begin();
            tx.update("todos", id, json!({ "title": format!("renamed {version}"), "done": true }))
                .expect("the update runs");
            tx.commit().expect("the commit");
        }
    });
    let sqlite_ms = once(&mut || {
        for (version, id) in updated_ids.iter().enumerate() {
            sqlite
                .prepare_cached(
                    "UPDATE records SET value = json_set(value, '$.title', ?, '$.done', json('true')) \
                     WHERE collection = 'todos' AND id = ?",
                )
                .expect("the SQL compiles")
                .execute((format!("renamed {version}"), id))
                .expect("the update runs");
        }
    });
    println!("| {WRITE_COUNT} updates of two fields, a commit each | {starlingdb_ms:.2} ms | {sqlite_ms:.2} ms | {WRITE_COUNT} |");

    let starlingdb_ms = once(&mut || {
        for id in &new_ids {
            let mut tx = db.begin();
            tx.delete("todos", id).expect("the delete runs");
            tx.commit().expect("the commit");
        }
    });
    let sqlite_ms = once(&mut || {
        for id in &new_ids {
            sqlite
                .prepare_cached("DELETE FROM records WHERE collection = 'todos' AND id = ?")
                .expect("the SQL compiles")
                .execute([id])
                .expect("the delete runs");
        }
    });
    println!("| {WRITE_COUNT} deletes, a commit each | {starlingdb_ms:.2} ms | {sqlite_ms:.2} ms | {WRITE_COUNT} |");

    db.close()?;
    drop(sqlite);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
