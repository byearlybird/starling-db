// Measures what a sync takes over a network. Prints JSON on stdout, one line per case and link:
//   cargo run --release --example bench_net <records> <changed> <dir>
//
// The server's copy sits behind a TCP socket on this machine, and every request and answer
// crosses it as JSON text. Each link then adds the delays a real link would: half its round trip
// time each way, and the time its speed needs to carry the bytes. Nothing is compressed.
// Each case runs five times with fresh changes, and the line gives the middle time.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use serde_json::json;
use starlingdb::{Db, Error, Result, SyncReply, SyncRequest};

#[allow(dead_code)]
#[path = "../tests/support/mod.rs"]
mod support;
use support::RustDb;

const RUNS: usize = 5;

/// A link: its name, its round trip in milliseconds, and its megabits a second up and down.
/// A speed of zero is no limit.
const LINKS: [(&str, u64, f64, f64); 4] = [
    ("this machine", 0, 0.0, 0.0),
    ("home broadband", 20, 10.0, 50.0),
    ("4G", 80, 3.0, 10.0),
    ("slow 3G", 300, 0.75, 1.5),
];

fn id_of(i: u64) -> String {
    format!("t{i:08}")
}

fn values_of(i: u64) -> serde_json::Value {
    json!({ "title": format!("todo {i}"), "done": false, "list": format!("list{}", i % 20), "notes": "x".repeat(60) })
}

fn io(error: impl std::fmt::Display) -> Error {
    Error::Invalid(error.to_string())
}

fn write_message(stream: &mut TcpStream, text: &str) -> std::io::Result<()> {
    stream.write_all(&(text.len() as u64).to_be_bytes())?;
    stream.write_all(text.as_bytes())
}

fn read_message(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut length = [0; 8];
    stream.read_exact(&mut length)?;
    let mut text = vec![0; u64::from_be_bytes(length) as usize];
    stream.read_exact(&mut text)?;
    Ok(String::from_utf8(text).expect("a message is text"))
}

/// Answers sync requests from the socket until the other end closes it. A message that is a list of
/// IDs and a title is the benchmark's way to change those records on the server.
fn serve(listener: TcpListener, path: String) {
    let mut server = Db::open(path, "server").expect("the server's file");
    let (mut stream, _) = listener.accept().expect("a connection");
    stream.set_nodelay(true).expect("no delay");
    while let Ok(text) = read_message(&mut stream) {
        let message: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let answer = if let Some(ids) = message["change"].as_array() {
            let mut tx = server.begin();
            for id in ids {
                tx.update("todos", id.as_str().expect("an id"), json!({ "title": message["title"] }))
                    .expect("an update");
            }
            tx.commit().expect("a commit");
            json!({ "root": server.root().map(|root| root.to_vec()) }).to_string()
        } else {
            let request = SyncRequest::from_json(&message).expect("a sync request");
            server.answer_sync(&request).expect("an answer").to_json().to_string()
        };
        write_message(&mut stream, &answer).expect("a written answer");
    }
}

/// How long a link of `megabits` a second takes to carry `bytes`.
fn carry(bytes: usize, megabits: f64) -> Duration {
    if megabits == 0.0 {
        Duration::ZERO
    } else {
        Duration::from_secs_f64(bytes as f64 * 8.0 / (megabits * 1_000_000.0))
    }
}

struct Cost {
    requests: usize,
    sent_bytes: usize,
    received_bytes: usize,
    ms: f64,
    waited_ms: f64,
}

/// Syncs `device` with the server behind `stream` over a link, and says what it cost.
fn sync_over(device: &mut Db, stream: &mut TcpStream, (_, round_trip_ms, up, down): (&str, u64, f64, f64)) -> Result<Cost> {
    let mut cost = Cost {
        requests: 0,
        sent_bytes: 0,
        received_bytes: 0,
        ms: 0.0,
        waited_ms: 0.0,
    };
    let mut waited = Duration::ZERO;
    let start = Instant::now();
    let exchange = |request: &SyncRequest| {
        let text = request.to_json().to_string();
        let wait = Duration::from_millis(round_trip_ms) / 2 + carry(text.len(), up);
        std::thread::sleep(wait);
        waited += wait;
        write_message(stream, &text).map_err(io)?;
        let answer = read_message(stream).map_err(io)?;
        let wait = Duration::from_millis(round_trip_ms) / 2 + carry(answer.len(), down);
        std::thread::sleep(wait);
        waited += wait;
        cost.requests += 1;
        cost.sent_bytes += text.len();
        cost.received_bytes += answer.len();
        SyncReply::from_json(&serde_json::from_str(&answer).map_err(io)?)
    };
    assert!(device.sync(exchange, drop)?);
    cost.ms = start.elapsed().as_secs_f64() * 1000.0;
    cost.waited_ms = waited.as_secs_f64() * 1000.0;
    Ok(cost)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [records, changed, dir] = args.as_slice() else {
        eprintln!("usage: bench_net <records> <changed> <dir>");
        std::process::exit(2);
    };
    let record_count: u64 = records.parse().expect("records is a number");
    let changed: u64 = changed.parse().expect("changed is a number");
    let mut seed: u64 = 1;
    let mut random_index = || {
        seed = seed * 48271 % 2147483647;
        seed % record_count
    };

    let server_path = format!("{dir}/net-server.db");
    let _ = std::fs::remove_file(&server_path);
    let mut server = Db::open(&server_path, "server")?;
    for batch in 0..record_count.div_ceil(10_000) {
        let mut tx = server.begin();
        for i in batch * 10_000..((batch + 1) * 10_000).min(record_count) {
            tx.insert("todos", &id_of(i), values_of(i))?;
        }
        tx.commit()?;
    }
    let device_path = format!("{dir}/net-device.db");
    std::fs::write(&device_path, server.to_bytes()?)?;
    let mut device = Db::open(&device_path, "device")?;

    drop(server);
    let listener = TcpListener::bind("127.0.0.1:0").map_err(io)?;
    let mut stream = TcpStream::connect(listener.local_addr().map_err(io)?).map_err(io)?;
    stream.set_nodelay(true).map_err(io)?;
    std::thread::spawn(move || serve(listener, server_path));

    // How many records each case changes on the server, and how many on the device.
    let cases = [
        ("nothing changed", 0, 0),
        ("changed on the server", changed, 0),
        ("changed on the device", 0, changed),
        ("half changed on each", changed / 2, changed / 2),
    ];
    let mut version = 0;
    for link in LINKS {
        for (case, on_server, on_device) in cases {
            let mut costs = Vec::new();
            for _ in 0..RUNS {
                version += 1;
                let ids: Vec<String> = (0..on_server).map(|_| id_of(random_index())).collect();
                write_message(
                    &mut stream,
                    &json!({ "change": ids, "title": format!("changed {version}") }).to_string(),
                )
                .map_err(io)?;
                let server_root = read_message(&mut stream).map_err(io)?;
                let mut tx = device.begin();
                for _ in 0..on_device {
                    tx.update("todos", &id_of(random_index()), json!({ "notes": format!("noted {version}") }))?;
                }
                tx.commit()?;
                costs.push(sync_over(&mut device, &mut stream, link)?);
                // The device's own changes move the server's root. So only a sync that sends no changes can
                // check the root here.
                if on_device == 0 {
                    let root = json!({ "root": device.root().map(|root| root.to_vec()) }).to_string();
                    assert_eq!(root, server_root);
                }
            }
            costs.sort_by(|a, b| a.ms.total_cmp(&b.ms));
            let cost = &costs[RUNS / 2];
            let round = |ms: f64| (ms * 10.0).round() / 10.0;
            println!(
                "{}",
                json!({
                    "link": link.0, "case": case, "requests": cost.requests, "sentBytes": cost.sent_bytes,
                    "receivedBytes": cost.received_bytes, "ms": round(cost.ms), "onTheLinkMs": round(cost.waited_ms),
                    "workMs": round(cost.ms - cost.waited_ms),
                })
            );
        }
    }
    Ok(())
}
