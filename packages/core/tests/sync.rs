// One copy syncing with another it always syncs with: a device with a server's copy.
// Native only: the npm package's tests run the same rules through the browser build.
#![cfg(not(target_arch = "wasm32"))]

use serde_json::json;
use starlingdb::{Change, Changed, Db, Error, SyncReply, SyncRequest, Synced};

fn db(device: &str) -> Db {
    Db::in_memory(device).unwrap()
}

fn insert(db: &mut Db, id: &str, title: &str) {
    let mut tx = db.begin();
    tx.insert("todos", id, json!({ "title": title, "done": false })).unwrap();
    tx.commit().unwrap();
}

fn update(db: &mut Db, id: &str, values: serde_json::Value) {
    let mut tx = db.begin();
    tx.update("todos", id, values).unwrap();
    tx.commit().unwrap();
}

fn changed(ids: &[&str]) -> Vec<Changed> {
    let changed = |id: &&str| Changed {
        collection: "todos".into(),
        id: (*id).into(),
    };
    ids.iter().map(changed).collect()
}

/// Syncs `device` with `server`, and returns what the device was told changed and, for each
/// request it made, how many changes went each way and whether it was a resend.
fn sync(device: &mut Db, server: &mut Db) -> (Vec<Changed>, Vec<(usize, usize, bool)>) {
    let mut requests = Vec::new();
    let changed = device
        .sync_with(|request| {
            let reply = server.answer_sync(request)?;
            requests.push((request.changes.len(), reply.changes.len(), request.resend));
            Ok(reply)
        })
        .unwrap();
    (changed, requests)
}

#[test]
fn two_devices_sync_through_a_servers_copy() {
    let (mut server, mut laptop, mut phone) = (db("server"), db("laptop"), db("phone"));
    insert(&mut laptop, "a", "Buy milk");
    insert(&mut phone, "b", "Call home");

    assert_eq!(sync(&mut laptop, &mut server).0, changed(&[]));
    assert_eq!(sync(&mut phone, &mut server).0, changed(&["a"]));
    assert_eq!(sync(&mut laptop, &mut server).0, changed(&["b"]));
    assert_eq!(laptop.root(), server.root());
    assert_eq!(phone.root(), server.root());

    // Each field goes to the other device, and neither is sent back what it sent.
    update(&mut laptop, "a", json!({ "title": "Buy oat milk" }));
    update(&mut phone, "a", json!({ "done": true }));
    assert_eq!(sync(&mut laptop, &mut server).1, [(1, 0, false)]);
    assert_eq!(sync(&mut phone, &mut server).1, [(1, 1, false)]);
    assert_eq!(sync(&mut laptop, &mut server).1, [(0, 1, false)]);
    let merged = json!({ "title": "Buy oat milk", "done": true });
    assert_eq!(laptop.begin().get("todos", "a").unwrap(), merged.as_object().cloned());
    assert_eq!(phone.begin().get("todos", "a").unwrap(), merged.as_object().cloned());

    // With nothing new, nothing is sent either way.
    assert_eq!(sync(&mut phone, &mut server).1, [(0, 0, false)]);
    assert_eq!(server.bookmarks(), ["laptop", "phone"]);
    assert_eq!(phone.bookmarks(), ["server"]);
}

#[test]
fn an_answer_that_never_arrives_is_made_up_for_by_sending_everything() {
    let (mut server, mut laptop, mut phone) = (db("server"), db("laptop"), db("phone"));
    insert(&mut laptop, "a", "Buy milk");
    sync(&mut laptop, &mut server);
    sync(&mut phone, &mut server);

    insert(&mut laptop, "b", "Call home");
    sync(&mut laptop, &mut server);
    insert(&mut phone, "c", "Water plants");
    // The server merges the phone's record and bookmarks it as holding "b", which it never gets.
    let lost = phone.sync_with(|request| {
        server.answer_sync(request)?;
        Err(Error::Invalid("the answer was lost".into()))
    });
    assert!(lost.is_err());
    assert_eq!(phone.begin().get("todos", "b").unwrap(), None);

    let (arrived, requests) = sync(&mut phone, &mut server);
    assert_eq!(arrived, changed(&["b"]));
    assert_eq!(requests, [(1, 0, false), (2, 3, true)]);
    assert_eq!(phone.root(), server.root());

    // And the bookmarks are good again: the next sync sends only what is new.
    update(&mut phone, "c", json!({ "done": true }));
    assert_eq!(sync(&mut phone, &mut server).1, [(1, 0, false)]);
    sync(&mut laptop, &mut server);
    assert_eq!(laptop.root(), phone.root());
}

#[test]
fn a_record_written_while_a_request_is_out_goes_with_the_next_one() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    insert(&mut laptop, "a", "Buy milk");

    let asked = laptop.ask_sync(false).unwrap();
    let reply = server.answer_sync(&asked.request).unwrap();
    insert(&mut laptop, "b", "Call home");
    assert_eq!(laptop.finish_sync(&asked, &reply).unwrap(), (changed(&[]), Synced::Written));
    // The bookmark did not move, so "a" is sent again, and "b" with it: never everything.
    assert_eq!(laptop.bookmarks(), Vec::<String>::new());
    assert_eq!(sync(&mut laptop, &mut server).1, [(2, 0, false)]);
    assert_eq!(laptop.root(), server.root());
}

#[test]
fn copies_that_differ_with_nothing_written_say_so() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    insert(&mut laptop, "a", "Buy milk");
    sync(&mut laptop, &mut server);
    // The server loses what it held, as one restored from an old copy would.
    let mut server = db("server");
    let asked = laptop.ask_sync(false).unwrap();
    assert_eq!(asked.request.changes, []);
    let reply = server.answer_sync(&asked.request).unwrap();
    assert_eq!(laptop.finish_sync(&asked, &reply).unwrap(), (changed(&[]), Synced::Differ));

    assert_eq!(sync(&mut laptop, &mut server).1, [(0, 0, false), (1, 0, true)]);
    assert_eq!(laptop.root(), server.root());
}

#[test]
fn a_request_that_names_no_device_changes_nothing() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    insert(&mut laptop, "a", "Buy milk");
    let mut request = laptop.ask_sync(false).unwrap().request;
    assert_eq!(request.device, "laptop");
    request.device = String::new();
    let refused = server.answer_sync(&request).unwrap_err();
    assert!(refused.to_string().contains("must name its device"), "{refused}");
    assert_eq!(server.root(), None);
    assert_eq!(server.bookmarks(), Vec::<String>::new());
}

#[test]
fn requests_and_replies_travel_as_json() {
    let (mut server, mut laptop) = (db("server"), db("laptop"));
    insert(&mut laptop, "a", "Buy milk");
    insert(&mut server, "b", "Call home");

    let request = laptop.ask_sync(false).unwrap().request;
    let sent = request.to_json();
    assert_eq!(
        sent,
        json!({
            "device": "laptop",
            "resend": false,
            "changes": [{ "collection": "todos", "id": "a", "record": "live\ndone 1.laptop false\ntitle 1.laptop \"Buy milk\"" }],
        })
    );
    assert_eq!(
        SyncRequest::from_json(&serde_json::from_str(&sent.to_string()).unwrap()).unwrap(),
        request
    );

    let reply = server.answer_sync(&request).unwrap();
    let answered = reply.to_json();
    assert_eq!(answered["root"].as_str().map(str::len), Some(32));
    assert_eq!(SyncReply::from_json(&answered).unwrap(), reply);
    // An empty copy's reply has no root.
    let empty = SyncReply {
        changes: Vec::new(),
        root: None,
    };
    assert_eq!(empty.to_json(), json!({ "changes": [] }));
    assert_eq!(SyncReply::from_json(&json!({ "changes": [] })).unwrap(), empty);

    for (bad, problem) in [
        (json!({ "changes": [], "resend": false }), "string `device`"),
        (json!({ "device": "laptop", "changes": [] }), "boolean `resend`"),
        (json!({ "device": "laptop", "resend": false }), "array `changes`"),
        (
            json!({ "device": "laptop", "resend": false, "changes": [{ "collection": "todos", "id": "a" }] }),
            "string `record`",
        ),
        (
            json!({ "device": "laptop", "resend": false, "changes": [{ "collection": "todos", "id": "a", "record": "live\ntitle 1.laptop  1" }] }),
            "canonical",
        ),
    ] {
        let refused = SyncRequest::from_json(&bad).unwrap_err().to_string();
        assert!(refused.contains(problem), "{refused}");
    }
    for bad in [
        json!({ "changes": [], "root": "abc" }),
        json!({ "changes": [], "root": 7 }),
        json!({ "root": null }),
    ] {
        assert!(SyncReply::from_json(&bad).is_err(), "{bad}");
    }
    assert!(Change::from_json(&json!("a")).is_err());
}
