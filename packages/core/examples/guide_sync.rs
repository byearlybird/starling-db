// The Rust code of the Merging and Files pages. The documentation site shows the regions, and
// `cargo test` builds it. Run with `cargo run --example guide_sync`.
use serde_json::json;
use starlingdb::{Change, Db, Result, records};

fn main() -> Result<()> {
    let dir = std::env::temp_dir().join("starlingdb-guide-sync");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("app.starling");

    // #region opens
    // A file on disk, locked until you close the database.
    let mut laptop = Db::open(&path, "laptop")?;

    // In memory. Lost when the value is dropped.
    let mut phone = Db::in_memory("phone")?;
    // #endregion

    let mut tx = laptop.begin();
    tx.insert("todos", "t1", json!({ "title": "Buy milk", "done": false }))?;
    tx.commit()?;

    // #region merge_from
    // Merge once in each direction. The order does not matter.
    phone.merge_from(&mut laptop)?;
    laptop.merge_from(&mut phone)?;
    assert_eq!(phone.root(), laptop.root());
    // #endregion

    let mut tx = laptop.begin();
    tx.update("todos", "t1", json!({ "done": true }))?;
    tx.commit()?;

    // #region send
    // On the laptop: get the changes the phone has not received yet, as text you can send.
    let changes: Vec<Change> = laptop.changes_since_bookmark("phone")?;
    let sent: Vec<(String, String, String)> = changes
        .into_iter()
        .map(|change| (change.collection, change.id, records::encode(&change.record)))
        .collect();
    laptop.bookmark("phone")?; // after the phone has received them
    // #endregion

    // #region receive
    // On the phone: merge the changes, then update what the user sees.
    let mut received = Vec::new();
    for (collection, id, text) in sent {
        let record = records::decode(&text)?;
        received.push(Change { collection, id, record });
    }
    let changed = phone.merge(&received)?;
    for record in &changed {
        println!("read {}/{} again", record.collection, record.id);
    }
    // #endregion

    // #region resend
    if phone.root() != laptop.root() {
        laptop.forget_bookmark("phone")?;
        let _every_record = laptop.changes_since_bookmark("phone")?;
    }
    // #endregion

    // #region bytes
    let bytes: Vec<u8> = laptop.to_bytes()?; // the whole database file
    let copy = Db::from_bytes(bytes, "laptop")?;
    // #endregion
    assert_eq!(copy.root(), laptop.root());

    // #region verify
    laptop.verify()?; // returns an error with the location of the damage, if there is any
    laptop.close()?;
    // #endregion
    Ok(())
}
