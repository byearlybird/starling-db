// Native only: the browser build has tests/web.rs.
#![cfg(not(target_arch = "wasm32"))]

use starlingdb::SlotStore;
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
            // Written in two commits with a key put and deleted in between, in different orders.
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
        // Same keys, same sizes: what is live stays the same size, blobs included.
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
    assert_eq!(sizes[150], sizes[299]);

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
fn changes_since_kept_compares_with_the_tree_kept_under_that_name() {
    let path = temp_path("kept");
    let mut store = SlotStore::open(&path).unwrap();
    let mut tx = store.begin();
    for i in 0..500 {
        tx.put(&format!("k{i:03}"), "first").unwrap();
    }
    tx.commit().unwrap();
    store.keep("early").unwrap();
    // Many commits after the bookmark: the kept tree's slots must not be reused under it.
    for round in 0..50 {
        let mut tx = store.begin();
        tx.put(&format!("k{:03}", round % 5), &format!("round {round}")).unwrap();
        tx.commit().unwrap();
        if round == 24 {
            store.keep("late").unwrap();
        }
    }
    let keys_since = |store: &mut SlotStore, name: &str| -> Vec<String> {
        let changes = store.changes_since_kept(name).unwrap();
        changes.iter().map(|change| change.key.to_string()).collect()
    };
    let changes = store.changes_since_kept("early").unwrap();
    assert_eq!(keys_since(&mut store, "early"), ["k000", "k001", "k002", "k003", "k004"]);
    assert!(changes.iter().all(|change| change.before.as_deref() == Some("first")));
    assert_eq!(changes[4].after.as_deref(), Some("round 49"));
    // The other name holds another tree: the one of round 24, which round 49 changed in every key again.
    let changes = store.changes_since_kept("late").unwrap();
    assert_eq!(changes.len(), 5);
    assert_eq!(changes[4].before.as_deref(), Some("round 24"));
    assert_eq!(store.changes_since_kept("never kept").unwrap().len(), 500);

    // Both are still there, and still held against reuse, after reopening.
    store.close().unwrap();
    let mut store = SlotStore::open(&path).unwrap();
    for round in 50..100 {
        let mut tx = store.begin();
        tx.put(&format!("k{:03}", 100 + round % 5), &format!("round {round}")).unwrap();
        tx.commit().unwrap();
    }
    assert_eq!(keys_since(&mut store, "early").len(), 10);
    assert_eq!(store.changes_since_kept("late").unwrap()[4].before.as_deref(), Some("round 24"));
    // Keeping under a name again moves that bookmark and no other.
    store.keep("early").unwrap();
    assert_eq!(keys_since(&mut store, "early"), [] as [&str; 0]);
    assert_eq!(keys_since(&mut store, "late").len(), 10);
    // Forgetting one leaves nothing kept under it, and the other as it was.
    store.forget("early").unwrap();
    store.forget("never kept").unwrap();
    assert_eq!(keys_since(&mut store, "early").len(), 500);
    assert_eq!(keys_since(&mut store, "late").len(), 10);
}

#[test]
fn a_forgotten_tree_no_longer_holds_its_slots() {
    let path = temp_path("forgotten");
    let mut store = SlotStore::open(&path).unwrap();
    let rewrite_all = |store: &mut SlotStore, round: u32| {
        let mut tx = store.begin();
        for i in 0..2000 {
            // The same length every round, so every tree needs slots of the same sizes.
            tx.put(&format!("k{i:04}"), &format!("round {round:02}")).unwrap();
        }
        tx.commit().unwrap();
    };
    let size = || std::fs::metadata(&path).unwrap().len();
    rewrite_all(&mut store, 0);
    store.keep("peer").unwrap();
    for round in 1..10 {
        rewrite_all(&mut store, round);
    }
    // While it is kept, the first tree stays in the file beside the ones that come and go.
    let with_kept_tree = size();
    store.forget("peer").unwrap();
    for round in 10..20 {
        rewrite_all(&mut store, round);
    }
    assert!(
        size() <= with_kept_tree,
        "the file grew from {with_kept_tree} to {} bytes after forgetting",
        size()
    );
    store.keep("peer").unwrap();
    for round in 20..30 {
        rewrite_all(&mut store, round);
    }
    assert!(
        size() <= with_kept_tree,
        "keeping again took more room than the first time: {} bytes",
        size()
    );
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
    store.keep("phone").unwrap();
    let mut tx = store.begin();
    tx.put("k0007", "changed").unwrap();
    tx.commit().unwrap();
    store.verify().unwrap();
    store.close().unwrap();

    // The first slots written: leaves and blobs, far from the root that opening reads.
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
