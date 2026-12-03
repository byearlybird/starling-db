// The Rust code of the Merging and Files pages. The documentation site shows the regions, and
// `cargo test` builds it. Run with `cargo run --example guide_sync`.
use serde_json::json;
use starlingdb::{Db, Result, SyncReply, SyncRequest, SyncStep};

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

    // #region sync
    // The phone asks and the laptop answers. The function takes each request to the other copy
    // and brings back its answer. The sync returns the records it changed on the phone, and
    // whether the two now hold the same records: they do, unless one was written to meanwhile.
    let synced = phone.sync_with(|request| laptop.answer_sync(request))?;
    for record in &synced.changed {
        println!("read {}/{} again", record.collection, record.id);
    }
    assert!(synced.same);
    // #endregion

    // #region answer
    // Between two machines, each request and its answer travel as JSON. A session keeps what the
    // phone has learned of the laptop's copy between requests.
    let mut session = phone.ask_sync()?;
    loop {
        let sent: String = session.request().to_json().to_string();

        // On the copy that answers: read the request, and send back the answer.
        let received = SyncRequest::from_json(&serde_json::from_str(&sent).expect("JSON"))?;
        let answer: String = laptop.answer_sync(&received)?.to_json().to_string();

        // On the copy that asked: finish with the answer. `step` is `Send` while there is more to
        // do, then `Same`, or `Differ` if a copy was written to meanwhile: then sync again.
        let reply = SyncReply::from_json(&serde_json::from_str(&answer).expect("JSON"))?;
        let (_changed, step) = phone.finish_sync(&mut session, &reply)?;
        if step != SyncStep::Send {
            assert_eq!(step, SyncStep::Same);
            break;
        }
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
