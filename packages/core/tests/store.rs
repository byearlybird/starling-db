// Native only. The browser build has its own tests in tests/web.rs.
#![cfg(not(target_arch = "wasm32"))]

use starlingdb::slots::SlotStore;
use starlingdb::slots::{Difference, slot_size_for};

fn temp_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("starlingdb-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn slot_sizes_step_up_by_about_root_two() {
    let sizes: Vec<u64> = [1, 65, 97, 129, 193, 257, 369, 1000, 4000, 5000].map(slot_size_for).to_vec();
    assert_eq!(sizes, [64, 96, 144, 144, 272, 272, 528, 1040, 4112, 5808]);
}

#[test]
fn the_root_depends_only_on_the_records() {
    let roots: Vec<_> = [false, true]
        .into_iter()
        .map(|reversed| {
            let mut store = SlotStore::open(temp_path(&format!("order-{reversed}"))).unwrap();
            let mut keys: Vec<u32> = (0..500).collect();
            if reversed {
                keys.reverse();
            }
            // Each store writes the keys in two commits, in a different order, with a key put and
            // deleted in between.
            for chunk in keys.chunks(250) {
                let mut tx = store.begin();
                for key in chunk {
                    tx.put(
                        &format!("k{key}"),
                        &format!("value {key}").repeat(if key % 7 == 0 { 100 } else { 1 }),
                    )
                    .unwrap();
                }
                tx.put("gone", "soon").unwrap();
                tx.delete("gone").unwrap();
                tx.commit().unwrap();
            }
            store.root()
        })
        .collect();
    assert!(roots.iter().all(|root| *root == roots[0] && root.is_some()), "{roots:?}");
}

#[test]
fn updates_reuse_freed_slots_and_survive_reopening() {
    let path = temp_path("reuse.starling");
    let mut store = SlotStore::open(&path).unwrap();
    let mut tx = store.begin();
    for i in 0..2000 {
        tx.put(&format!("k{i:04}"), &"x".repeat(if i % 10 == 0 { 600 } else { 50 }))
            .unwrap();
    }
    tx.commit().unwrap();
    let mut sizes = Vec::new();
    for round in 0..300 {
        let mut tx = store.begin();
        // Same keys and same sizes, so the live data stays the same size, blobs included.
        let i = round * 7 % 70;
        tx.put(
            &format!("k{i:04}"),
            &format!("{round:03}").repeat(if i % 10 == 0 { 200 } else { 16 }),
        )
        .unwrap();
        tx.commit().unwrap();
        sizes.push(std::fs::metadata(&path).unwrap().len());
    }
    let root = store.root();
    store.close().unwrap();
    // The file stops growing once commits reuse the slots earlier ones freed.
    assert_eq!(sizes[200], sizes[299]);

    let mut reopened = SlotStore::open(&path).unwrap();
    assert_eq!(reopened.root(), root);
    assert_eq!(reopened.begin().get("k0007").unwrap().as_deref(), Some("291".repeat(16).as_str()));
    assert_eq!(reopened.begin().range(None, None).unwrap().len(), 2000);
}

#[test]
fn diff_finds_exactly_the_keys_whose_values_differ() {
    let mut stores = ["diff-a", "diff-b"].map(|name| {
        let mut store = SlotStore::open(temp_path(name)).unwrap();
        let mut tx = store.begin();
        for i in 0..3000 {
            tx.put(&format!("k{i:04}"), &format!("value {i}")).unwrap();
        }
        tx.commit().unwrap();
        store
    });
    let [a, b] = &mut stores;
    assert_eq!(a.diff_to(b).unwrap(), []);

    let long = "long ".repeat(200); // stored in a slot of its own
    let mut tx = b.begin();
    tx.put("k0500", "changed").unwrap();
    tx.put("k1500", &long).unwrap();
    tx.put("k9999", "added").unwrap();
    tx.delete("k2500").unwrap();
    tx.commit().unwrap();

    let difference = |key: &str, before: Option<&str>, after: Option<&str>| Difference {
        key: key.into(),
        before: before.map(Into::into),
        after: after.map(Into::into),
    };
    assert_eq!(
        a.diff_to(b).unwrap(),
        [
            difference("k0500", Some("value 500"), Some("changed")),
            difference("k1500", Some("value 1500"), Some(&long)),
            difference("k2500", Some("value 2500"), None),
            difference("k9999", None, Some("added")),
        ]
    );
}

#[test]
fn a_tree_elsewhere_is_compared_through_the_summaries_of_the_nodes_it_does_not_share() {
    let fill = |name: &str, changed: Option<&str>| {
        let mut store = SlotStore::open(temp_path(name)).unwrap();
        let mut tx = store.begin();
        for i in 0..3000 {
            // Some values are too large to sit in their node. A summary holds only their hashes.
            tx.put(&format!("k{i:04}"), &"x".repeat(if i % 100 == 0 { 600 } else { 20 }))
                .unwrap();
        }
        if let Some(key) = changed {
            tx.put(key, "changed").unwrap();
        }
        tx.commit().unwrap();
        store
    };
    let (mut ours, mut theirs) = (fill("summaries-ours", None), fill("summaries-theirs", Some("k1234")));

    // Every node appears once, the root among them. There is about one node for every thirty keys.
    let pointers = ours.node_pointers().unwrap();
    assert!(pointers.contains_key(&ours.root().unwrap()));
    assert!((3000 / 45..3000 / 20).contains(&pointers.len()), "{} nodes", pointers.len());
    // Each summary names its node: it parses to a node with the same hash.
    for (hash, pointer) in &pointers {
        let summary = ours.summary(pointer).unwrap();
        assert_eq!(starlingdb::mst::parse_summary(&summary).unwrap().0, *hash);
    }

    // The only nodes of theirs that we lack are the few on the path to the key that differs. From
    // their summaries and our own nodes, the difference is that one key.
    let theirs_pointers = theirs.node_pointers().unwrap();
    let fetched: std::collections::HashMap<_, _> = theirs_pointers
        .iter()
        .filter(|(hash, _)| !pointers.contains_key(*hash))
        .map(|(_, pointer)| {
            let (hash, node) = starlingdb::mst::parse_summary(&theirs.summary(pointer).unwrap()).unwrap();
            (hash, std::sync::Arc::new(node))
        })
        .collect();
    assert!((1..8).contains(&fetched.len()), "{} nodes", fetched.len());
    let mut keys = Vec::new();
    ours.diff_remote(&pointers, theirs.root(), &fetched, &mut |difference| {
        keys.push(difference.key.to_string());
        true
    })
    .unwrap();
    assert_eq!(keys, ["k1234"]);

    // It stops where the caller says. A tree with no root lacks every key of ours.
    let mut keys = Vec::new();
    ours.diff_remote(&pointers, None, &Default::default(), &mut |difference| {
        keys.push(difference.key.to_string());
        keys.len() < 2
    })
    .unwrap();
    assert_eq!(keys, ["k0000", "k0001"]);

    // A node of theirs that is neither sent nor held here is where it stops, not a wrong answer.
    let ended = ours
        .diff_remote(&pointers, theirs.root(), &Default::default(), &mut |_| {
            panic!("nothing is known to differ")
        })
        .unwrap();
    assert!(!ended);

    let mut empty = SlotStore::open(temp_path("summaries-empty")).unwrap();
    assert!(empty.node_pointers().unwrap().is_empty());
    empty
        .diff_remote(&Default::default(), None, &Default::default(), &mut |_| panic!("nothing differs"))
        .unwrap();
}

#[test]
fn replaced_trees_give_their_slots_back() {
    let path = temp_path("reuse");
    let mut store = SlotStore::open(&path).unwrap();
    let rewrite_all = |store: &mut SlotStore, round: u32| {
        let mut tx = store.begin();
        for i in 0..2000 {
            // Values have the same length every round, so every tree needs slots of the same sizes.
            tx.put(&format!("k{i:04}"), &format!("round {round:02}")).unwrap();
        }
        tx.commit().unwrap();
    };
    let size = || std::fs::metadata(&path).unwrap().len();
    for round in 0..4 {
        rewrite_all(&mut store, round);
    }
    // A slot is reused only once neither meta on disk reaches it. So the file holds a few trees and
    // no more. The free list's own slot grows a little as it fills.
    let settled = size();
    for round in 4..30 {
        rewrite_all(&mut store, round);
    }
    assert!(size() <= settled + settled / 50, "the file grew from {settled} to {} bytes", size());
}

/// Writes `bytes` over the file at `offset_bytes`, as a bad write would.
fn spoil(path: &std::path::Path, offset_bytes: u64, bytes: &[u8]) {
    use std::os::unix::fs::FileExt;
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.write_all_at(bytes, offset_bytes).unwrap();
}

#[test]
fn losing_either_metas_page_leaves_the_commit_in_the_other() {
    const PAGE_BYTES: usize = 16 * 1024;
    for (lost_page, surviving) in [(0, "first"), (1, "second")] {
        let path = temp_path(&format!("meta-page-{lost_page}.starling"));
        let mut store = SlotStore::open(&path).unwrap();
        for value in ["first", "second"] {
            let mut tx = store.begin();
            tx.put("key", value).unwrap();
            tx.commit().unwrap();
        }
        store.close().unwrap();

        spoil(&path, (lost_page * PAGE_BYTES) as u64, &vec![0xff; PAGE_BYTES]);

        let mut reopened = SlotStore::open(&path).unwrap();
        assert_eq!(reopened.begin().get("key").unwrap().as_deref(), Some(surviving));
        reopened.verify().unwrap();
    }
}

#[test]
fn verify_finds_damage_that_opening_does_not_read() {
    let path = temp_path("verify.starling");
    let mut store = SlotStore::open(&path).unwrap();
    let mut tx = store.begin();
    for i in 0..2000 {
        tx.put(&format!("k{i:04}"), &"x".repeat(if i % 10 == 0 { 600 } else { 50 }))
            .unwrap();
    }
    tx.commit().unwrap();
    store.verify().unwrap();
    store.close().unwrap();

    // The first slots written hold leaves and blobs, far from the root that opening reads.
    spoil(&path, 2 * 16 * 1024, &[0xff; 4096]);

    let reopened = SlotStore::open(&path).unwrap();
    let error = reopened.verify().unwrap_err();
    assert!(matches!(error, starlingdb::Error::Damaged(_)), "{error}");
}

#[test]
fn verify_finds_damage_to_slots_the_store_has_already_read() {
    let path = temp_path("verify-read.starling");
    let mut store = SlotStore::open(&path).unwrap();
    let mut tx = store.begin();
    for i in 0..2000 {
        tx.put(&format!("k{i:04}"), &"x".repeat(50)).unwrap();
    }
    tx.commit().unwrap();
    store.close().unwrap();

    // Reading every slot checks each one, and a store does not check a slot twice.
    let mut store = SlotStore::open(&path).unwrap();
    assert_eq!(store.begin().range(None, None).unwrap().len(), 2000);
    spoil(&path, 2 * 16 * 1024, &[0xff; 4096]);

    let error = store.verify().unwrap_err();
    assert!(matches!(error, starlingdb::Error::Damaged(_)), "{error}");
}

#[test]
fn dropping_a_store_writes_what_it_committed() {
    // `close` is the way to learn whether the last write reached the disk. A store that is dropped
    // instead still tries, so forgetting to close does not lose the commit.
    let dir = std::env::temp_dir().join(format!("starling-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("drop.starling");
    {
        let mut db = starlingdb::Db::open(&path, "a").unwrap();
        let mut tx = db.begin();
        tx.insert("todos", "t1", serde_json::json!({ "title": "Buy milk" })).unwrap();
        tx.commit().unwrap();
    }
    let mut db = starlingdb::Db::open(&path, "a").unwrap();
    assert!(db.begin().get("todos", "t1").unwrap().is_some());
    drop(db);
    std::fs::remove_dir_all(&dir).unwrap();
}
