// Tests of the JavaScript API on real OPFS files. They run in a dedicated worker of a headless browser:
//
//   wasm-pack test --headless --chrome packages/core --test web
//
// The native tests cover what the database does. These cover what only the browser build has: the
// OPFS file, and values crossing to and from JavaScript.
#![cfg(target_arch = "wasm32")]

use js_sys::{Function, JSON, Map};
use starlingdb::file::FileSystemSyncAccessHandle;
use starlingdb::wasm::WasmDb;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_dedicated_worker);

#[wasm_bindgen(inline_js = r#"
export async function open_handle(name, fresh) {
  const directory = await navigator.storage.getDirectory();
  if (fresh) await directory.removeEntry(name).catch(() => {});
  const file = await directory.getFileHandle(name, { create: true });
  return file.createSyncAccessHandle();
}"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn open_handle(name: &str, fresh: bool) -> Result<JsValue, JsValue>;
}

type Test = Result<(), JsValue>;

/// A database in memory that starts as `bytes`. It uses Rust's own in-memory file. JavaScript makes
/// one with the npm package's `memoryFile`, which that package's own tests cover.
fn in_memory(device: &str, bytes: Vec<u8>) -> Result<WasmDb, JsValue> {
    let db = starlingdb::Db::from_bytes(bytes, device).map_err(|error| JsValue::from_str(&error.to_string()))?;
    Ok(WasmDb::from_db(db))
}

/// Opens the database in the OPFS file `name`, and empties the file first when `fresh`. Tests share
/// one origin, so each test uses file names of its own.
async fn open(name: &str, device: &str, fresh: bool) -> Result<WasmDb, JsValue> {
    let handle: FileSystemSyncAccessHandle = open_handle(name, fresh).await?.unchecked_into();
    Ok(WasmDb::new(handle, device)?)
}

fn js(json: &str) -> JsValue {
    JSON::parse(json).expect("the test wrote JSON")
}

fn json(value: &JsValue) -> String {
    JSON::stringify(value).expect("the value is JSON").into()
}

fn message(error: impl Into<JsValue>) -> String {
    js_sys::Error::from(error.into()).message().into()
}

#[wasm_bindgen_test]
async fn records_survive_a_close_and_reopen() -> Test {
    let db = open("reopen.starling", "laptop", true).await?;
    assert_eq!(db.root()?, None);
    db.insert("todos", "t1", js(r#"{"title":"Buy milk","done":false}"#))?;
    let root = db.root()?;
    db.close()?;

    let db = open("reopen.starling", "laptop", false).await?;
    assert_eq!(db.root()?, root);
    assert_eq!(json(&db.get("todos", "t1")?), r#"{"done":false,"title":"Buy milk"}"#);
    db.close()?;
    Ok(())
}

#[wasm_bindgen_test]
fn a_database_in_memory_needs_no_file() -> Test {
    let db = in_memory("laptop", Vec::new())?;
    db.insert("todos", "t1", js(r#"{"title":"Buy milk","done":false}"#))?;
    assert_eq!(json(&db.get("todos", "t1")?), r#"{"done":false,"title":"Buy milk"}"#);
    assert!(db.root()?.is_some());
    db.close()?;
    Ok(())
}

#[wasm_bindgen_test]
fn collections_are_listed() -> Test {
    let db = in_memory("laptop", Vec::new())?;
    db.insert("todos", "t1", js(r#"{"title":"Buy milk"}"#))?;
    db.insert("lists", "l1", js(r#"{"name":"Home"}"#))?;
    assert_eq!(db.collections()?, ["lists", "todos"]);
    db.close()?;
    Ok(())
}

#[wasm_bindgen_test]
fn stamps_and_deleted_ids_are_read() -> Test {
    let db = in_memory("laptop", Vec::new())?;
    db.insert("todos", "t1", js(r#"{"title":"Buy milk","done":false}"#))?;
    db.update("todos", "t1", js(r#"{"done":true}"#))?;
    db.insert("todos", "t2", js(r#"{"title":"Ship"}"#))?;
    db.delete("todos", "t2")?;

    assert_eq!(
        json(&db.stamps("todos", "t1")?),
        r#"{"done":{"counter":2,"device":"laptop"},"title":{"counter":1,"device":"laptop"}}"#
    );
    assert!(db.stamps("todos", "t2")?.is_undefined());
    assert_eq!(db.deleted_ids("todos", None)?, ["t2"]);
    db.close()?;
    Ok(())
}

#[wasm_bindgen_test]
fn a_database_opens_from_another_ones_bytes() -> Test {
    let db = in_memory("laptop", Vec::new())?;
    db.insert("todos", "t1", js(r#"{"title":"Buy milk"}"#))?;
    let bytes = db.to_bytes()?;
    assert_eq!(db.size_bytes()?, bytes.len() as f64);

    let copy = in_memory("editor", bytes)?;
    assert_eq!(copy.root(), db.root());
    assert_eq!(json(&copy.get("todos", "t1")?), r#"{"title":"Buy milk"}"#);
    Ok(())
}

#[wasm_bindgen_test]
async fn values_cross_as_plain_javascript() -> Test {
    let db = open("values.starling", "laptop", true).await?;
    db.write(js(r#"[
        {"op":"insert","collection":"todos","id":"t1","values":{"title":"Buy milk","list":"home","tags":["errand"],"note":null}},
        {"op":"insert","collection":"todos","id":"t2","values":{"title":"Ship","list":"work","tags":[],"place":{"city":"Oslo"}}},
        {"op":"insert","collection":"todos","id":"t3","values":{"title":"Call","tags":[]}}
    ]"#))?;

    assert_eq!(
        json(&db.get("todos", "t2")?),
        r#"{"list":"work","place":{"city":"Oslo"},"tags":[],"title":"Ship"}"#
    );
    assert!(db.get("todos", "missing")?.is_undefined());
    assert_eq!(json(&db.state("todos", "missing")?), r#"{"kind":"absent"}"#);

    let found = db.query("todos", js(r#"{"where":{"tags":{"contains":"errand"}}}"#))?;
    assert_eq!(
        json(&found),
        r#"[{"id":"t1","values":{"list":"home","note":null,"tags":["errand"],"title":"Buy milk"}}]"#
    );
    assert_eq!(js_sys::Array::from(&db.query("todos", JsValue::UNDEFINED)?).length(), 3);
    assert_eq!(db.count("todos", js(r#"{"where":{"list":{"in":["home","work"]}},"limit":1}"#))?, 2);

    let counts: Map = db.count_by("todos", "list", JsValue::UNDEFINED)?;
    assert_eq!(counts.size(), 3);
    assert_eq!(counts.get(&"home".into()), 1);
    assert_eq!(counts.get(&"work".into()), 1);
    assert_eq!(counts.get(&JsValue::UNDEFINED), 1); // t3 has no list
    let counts: Map = db.count_by("todos", "list", js(r#"{"where":{"list":{"not":"home"}}}"#))?;
    assert_eq!(counts.size(), 1);
    assert!(message(db.count_by("todos", "list", js(r#"{"list":"home"}"#)).unwrap_err()).contains("list"));
    db.close()?;
    Ok(())
}

#[wasm_bindgen_test]
async fn a_transaction_commits_all_of_it_or_none() -> Test {
    let db = open("transaction.starling", "laptop", true).await?;
    let insert_two = Function::new_with_args(
        "tx",
        r#"tx.insert("todos", "t1", { done: false });
           tx.update("todos", "t1", { done: !tx.get("todos", "t1").done });
           return tx.count("todos");"#,
    );
    assert_eq!(db.transaction(&insert_two)?, 1);
    assert_eq!(json(&db.get("todos", "t1")?), r#"{"done":true}"#);

    let throws = Function::new_with_args("tx", r#"tx.insert("todos", "t2", {}); throw new Error("stop");"#);
    assert_eq!(message(db.transaction(&throws).unwrap_err()), "stop");
    let is_async = Function::new_with_args("tx", r#"tx.insert("todos", "t3", {}); return Promise.resolve();"#);
    assert!(message(db.transaction(&is_async).unwrap_err()).contains("must not be async"));
    assert_eq!(db.count("todos", JsValue::UNDEFINED)?, 1);

    // A `tx` kept past its function no longer works.
    let keeps = Function::new_with_args("tx", "return () => tx.count('todos');");
    let kept: Function = db.transaction(&keeps)?.unchecked_into();
    assert!(message(kept.call0(&JsValue::NULL).unwrap_err()).contains("has ended"));
    db.close()?;
    Ok(())
}

#[wasm_bindgen_test]
async fn a_refused_call_throws_an_error_that_says_why() -> Test {
    let db = open("refused.starling", "laptop", true).await?;
    db.insert("todos", "t1", js("{}"))?;
    assert!(message(db.insert("todos", "t1", js("{}")).unwrap_err()).contains("t1"));
    assert!(message(db.insert("todos", "t2", JsValue::UNDEFINED).unwrap_err()).contains("JSON can hold"));
    assert!(message(db.query("todos", js(r#"{"where":{"done":{"like":"x"}}}"#)).unwrap_err()).contains("like"));
    assert_eq!(db.count("todos", JsValue::UNDEFINED)?, 1);
    db.close()?;
    Ok(())
}

#[wasm_bindgen_test]
async fn merges_report_the_records_they_changed() -> Test {
    let laptop = open("merge-laptop.starling", "laptop", true).await?;
    let phone = open("merge-phone.starling", "phone", true).await?;
    laptop.insert("todos", "t1", js(r#"{"title":"Buy milk"}"#))?;

    let merged = json(&phone.merge_from(&laptop)?);
    assert!(
        merged.starts_with(r#"[{"after":""#) && merged.ends_with(r#"","collection":"todos","id":"t1"}]"#),
        "{merged}"
    );
    assert_eq!(json(&phone.merge_from(&laptop)?), "[]");

    // The same, through a sync. Its requests and answers are plain JSON to send between devices.
    phone.update("todos", "t1", js(r#"{"done":true}"#))?;
    let mut session = laptop.ask_sync()?;
    let mut finished = json(&JsValue::NULL);
    for _ in 0..4 {
        let reply = js(&json(&phone.answer_sync(js(&json(&session.request())))?));
        finished = json(&laptop.finish_sync(&mut session, reply)?);
        if finished.ends_with(r#""next":"same"}"#) {
            break;
        }
    }
    assert_eq!(finished, r#"{"changed":[{"collection":"todos","id":"t1"}],"next":"same"}"#);
    assert_eq!(laptop.root(), phone.root());

    // Changes also merge in as they are. Each change is a record in its text encoding.
    let changes = js(r#"[{"collection":"todos","id":"t2","record":"1.tablet\ntitle \"Ship\""}]"#);
    assert_eq!(json(&laptop.merge(changes)?), r#"[{"collection":"todos","id":"t2"}]"#);
    laptop.close()?;
    phone.close()?;
    Ok(())
}
