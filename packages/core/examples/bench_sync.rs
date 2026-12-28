// Measures what a sync costs between a server's copy and a device. Prints JSON on stdout, one line
// per case:
//   cargo run --release --example bench_sync <records> <dir>
//
// Each line gives the number of requests, the bytes of JSON each way, the largest request or
// answer, and the time taken. The copies are files in <dir>. The device starts as a copy of the server's
// file, so the two share every record until a case changes some.
use std::time::Instant;

use serde_json::json;
use starling_db::{Db, Result, SyncRequest};

#[allow(dead_code)]
#[path = "../tests/support/mod.rs"]
mod support;
use support::RustDb;

fn id_of(i: u64) -> String {
    format!("t{i:08}")
}

fn values_of(i: u64) -> serde_json::Value {
    json!({ "title": format!("todo {i}"), "done": false, "list": format!("list{}", i % 20), "notes": "x".repeat(60) })
}

fn open(dir: &str, name: &str, device: &str) -> Result<Db> {
    let path = format!("{dir}/{name}.db");
    let _ = std::fs::remove_file(&path);
    Db::open(path, device)
}

/// Syncs `device` with `server`, and prints what it cost as one line of JSON.
fn measure(case: &str, device: &mut Db, server: &mut Db) -> Result<()> {
    let (mut requests, mut sent_bytes, mut received_bytes, mut largest_bytes) = (0, 0, 0, 0);
    let start = Instant::now();
    let mut changed = 0;
    let exchange = |request: &SyncRequest| {
        let reply = server.answer_sync(request)?;
        let (request_bytes, reply_bytes) = (request.to_json().to_string().len(), reply.to_json().to_string().len());
        requests += 1;
        sent_bytes += request_bytes;
        received_bytes += reply_bytes;
        largest_bytes = largest_bytes.max(request_bytes).max(reply_bytes);
        Ok(reply)
    };
    device.sync(exchange, |arrived| changed += arrived.len())?;
    let ms = (start.elapsed().as_secs_f64() * 100_000.0).round() / 100.0;
    assert_eq!(device.root(), server.root());
    println!(
        "{}",
        json!({
            "case": case, "requests": requests, "sentBytes": sent_bytes, "receivedBytes": received_bytes,
            "largestBytes": largest_bytes, "changedHere": changed, "ms": ms,
        })
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [records, dir] = args.as_slice() else {
        eprintln!("usage: bench_sync <records> <dir>");
        std::process::exit(2);
    };
    let record_count: u64 = records.parse().expect("records is a number");
    let mut seed: u64 = 1;
    let mut random_index = || {
        seed = seed * 48271 % 2147483647;
        seed % record_count
    };

    let mut server = open(dir, "sync-server", "server")?;
    for batch in 0..record_count.div_ceil(10_000) {
        let mut tx = server.begin();
        for i in batch * 10_000..((batch + 1) * 10_000).min(record_count) {
            tx.insert("todos", &id_of(i), values_of(i))?;
        }
        tx.commit()?;
    }
    // Records large enough that sending one costs more than finding it.
    let mut tx = server.begin();
    for i in 0..200 {
        tx.insert(
            "notes",
            &id_of(i),
            json!({ "title": format!("note {i}"), "body": "y".repeat(20_000) }),
        )?;
    }
    tx.commit()?;
    let device_path = format!("{dir}/sync-device.db");
    std::fs::write(&device_path, server.to_bytes()?)?;
    let mut device = Db::open(&device_path, "device")?;

    measure("nothing changed", &mut device, &mut server)?;

    let mut tx = device.begin();
    tx.update("todos", &id_of(random_index()), json!({ "done": true }))?;
    tx.commit()?;
    let mut tx = server.begin();
    tx.update("todos", &id_of(random_index()), json!({ "done": true }))?;
    tx.commit()?;
    measure("one record changed on each side", &mut device, &mut server)?;

    let mut tx = server.begin();
    for version in 0..1000 {
        tx.update("todos", &id_of(random_index()), json!({ "title": format!("changed {version}") }))?;
    }
    tx.commit()?;
    measure("1,000 records changed on the server", &mut device, &mut server)?;

    let mut tx = device.begin();
    for version in 0..1000 {
        tx.update(
            "todos",
            &id_of(random_index()),
            json!({ "title": format!("changed here {version}") }),
        )?;
    }
    tx.commit()?;
    measure("1,000 records changed on the device", &mut device, &mut server)?;

    let mut tx = device.begin();
    for i in 0..100 {
        tx.update("notes", &id_of(i), json!({ "title": format!("changed here {i}") }))?;
    }
    tx.commit()?;
    measure("100 records of 20 KB changed on the device", &mut device, &mut server)?;

    // The same records changed on both sides while apart, in different fields.
    let mut tx = device.begin();
    for i in 0..1000 {
        tx.update("todos", &id_of(i), json!({ "done": true }))?;
    }
    tx.commit()?;
    let mut tx = server.begin();
    for i in 0..1000 {
        tx.update("todos", &id_of(i), json!({ "title": format!("changed there {i}") }))?;
    }
    tx.commit()?;
    measure("1,000 records changed on both sides", &mut device, &mut server)?;

    let mut tx = device.begin();
    for i in 0..100 {
        tx.update("notes", &id_of(i), json!({ "title": format!("changed again {i}") }))?;
    }
    tx.commit()?;
    let mut tx = server.begin();
    for i in 0..100 {
        tx.update("notes", &id_of(i), json!({ "pinned": true }))?;
    }
    tx.commit()?;
    measure("100 records of 20 KB changed on both sides", &mut device, &mut server)?;

    let mut empty = open(dir, "sync-empty", "empty")?;
    measure("a device with no records", &mut empty, &mut server)?;

    let mut empty = open(dir, "sync-empty-server", "empty-server")?;
    measure("a server with no records", &mut device, &mut empty)?;
    Ok(())
}
