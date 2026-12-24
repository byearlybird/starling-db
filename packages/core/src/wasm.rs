// `api` as JavaScript classes. `api` does the work, in JSON. This file only carries each value
// between JavaScript and JSON, and gives JavaScript the names and shapes it expects: `undefined`
// for nothing, a `Map` for counts, and an `Error` with a `code` for a failure.
use serde_json::{Value as Json, json};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::api::{self, Database, Operations, Transaction};
use crate::db::{Changed, Db};
use crate::file::{File, FileSystemSyncAccessHandle};
use crate::query::Scalar;
use crate::sync::{SyncStep, Syncer};
use crate::{Error, Result};

type Thrown<T> = std::result::Result<T, JsValue>;

// wasm-bindgen would declare every value that crosses as `any`. Instead, wasm.d.ts declares the
// classes, generic over the app's collections. So each item below skips its own declaration.
#[wasm_bindgen(typescript_custom_section)]
const DECLARATIONS: &str = include_str!("wasm.d.ts");

/// An `Error` whose `code` is the error's `Error::code`, for JavaScript to tell errors apart by.
impl From<Error> for JsValue {
    fn from(error: Error) -> JsValue {
        let thrown = js_sys::Error::new(&error.to_string());
        js_sys::Reflect::set(&thrown, &"code".into(), &error.code().into()).expect("an Error takes any property");
        thrown.into()
    }
}

thread_local! {
    /// Takes a rejection and does nothing with it. Made once, because `catch` needs a function.
    static IGNORE: Closure<dyn FnMut(JsValue)> = Closure::new(|_: JsValue| {});
}

/// Marks a promise's rejection as handled.
fn ignore_rejection(thenable: &JsValue) {
    IGNORE.with(|ignore| {
        let _ = js_sys::Promise::resolve(thenable).catch(ignore);
    });
}

fn thrown<T>(result: Result<T>) -> Thrown<T> {
    result.map_err(JsValue::from)
}

/// Converts a JavaScript value to the JSON it stringifies to. `what` names the value in the error
/// for a value that JSON cannot hold.
///
/// `JSON.stringify` alone would turn some values into others without saying so: a `Date` into a
/// string, a `Map` or `Set` into `{}`, `NaN` into `null`. A record stored that way reads back as
/// something else than the app wrote. So `json_problem` looks for those first, and they are
/// refused. A property whose value is `undefined` is still left out, as `JSON.stringify` leaves it.
fn from_js(value: &JsValue, what: &str) -> Result<Json> {
    json_from_js(value, what, false)
}

/// `from_js`, which with `is_query` also refuses an `undefined` inside an option. A condition left
/// out would match more records than the app asked for.
fn json_from_js(value: &JsValue, what: &str, is_query: bool) -> Result<Json> {
    if let Some(problem) = json_problem(value, is_query) {
        return Err(Error::Invalid(format!("{what} must be a value JSON can hold, but {problem}")));
    }
    let not_json = || Error::Invalid(format!("{what} must be a value JSON can hold"));
    let text = js_sys::JSON::stringify(value)
        .map_err(|_| not_json())?
        .as_string()
        .ok_or_else(not_json)?;
    serde_json::from_str(&text).map_err(|_| not_json())
}

// The check runs in JavaScript, because a walk from Rust would cross into JavaScript for every
// field, which made a bulk write of 100,000 records a quarter slower.
#[wasm_bindgen(inline_js = r#"
const BINARY = "binary data: store it as a base64 string";
const LOSSY = [
  [Date, "a Date: store date.toISOString() or date.getTime()"],
  [Map, "a Map: store Object.fromEntries(map) or [...map]"],
  [Set, "a Set: store [...set]"],
  [WeakMap, "a WeakMap"],
  [WeakSet, "a WeakSet"],
  [RegExp, "a RegExp: store its source"],
  [Error, "an Error: store its message"],
  [Promise, "a Promise: await it first"],
  [ArrayBuffer, BINARY],
];
const PLAIN_OBJECT = Object.prototype;
const PLAIN_ARRAY = Array.prototype;

// Returns where under `at` and what in `value` JSON cannot hold, or `undefined` if it can hold all.
// `within` holds the objects that `value` is inside of, so that an object inside itself is found.
// An object reached twice by different paths is no cycle, and JSON holds it twice.
function problem(value, at, noUndefined, within, isQuery) {
  switch (typeof value) {
    case "string":
    case "boolean":
      return undefined;
    case "number":
      return Number.isFinite(value) ? undefined : [at, `${value}, which JSON has no number for`];
    case "undefined":
      return noUndefined ? [at, "undefined"] : undefined;
    case "function":
      return [at, "a function"];
    case "symbol":
      return [at, "a symbol"];
    case "bigint":
      return [at, "a bigint: store it as a string"];
  }
  if (value === null) return undefined;
  const prototype = Object.getPrototypeOf(value);
  if (prototype !== PLAIN_OBJECT && prototype !== PLAIN_ARRAY) {
    for (const [type, what] of LOSSY) if (value instanceof type) return [at, what];
    if (ArrayBuffer.isView(value)) return [at, BINARY];
    if (typeof value.toJSON === "function") return [at, "an object with a toJSON method: store what toJSON returns"];
  }
  if (within.has(value)) return [at, "the object it is inside of"];
  within.add(value);
  let found;
  if (Array.isArray(value)) {
    for (let index = 0; index < value.length && !found; index++) {
      found = problem(value[index], `${at}[${index}]`, true, within, isQuery);
    }
  } else {
    for (const key of Object.keys(value)) {
      found = problem(value[key], `${at}.${key}`, isQuery && at !== "", within, isQuery);
      if (found) break;
    }
  }
  within.delete(value);
  return found;
}

export function json_problem(value, isQuery) {
  if (value === undefined) return "it is undefined";
  let found;
  try {
    found = problem(value, "", false, new Set(), isQuery);
  } catch (error) {
    // Nested deeper than the stack goes. `JSON.stringify` would fail on it too.
    if (error instanceof RangeError) return "it is nested too deeply";
    throw error;
  }
  if (!found) return undefined;
  const [at, what] = found;
  return at ? `at ${at} it holds ${what}` : `it is ${what}`;
}
"#)]
extern "C" {
    /// Says what in `value` JSON cannot hold, and where. `undefined` if JSON can hold all of it.
    fn json_problem(value: &JsValue, is_query: bool) -> Option<String>;
}

/// Like `from_js`, for the options of a query, which JavaScript may leave out.
fn query_from_js(value: &JsValue, what: &str) -> Result<Option<Json>> {
    match value.is_undefined() {
        true => Ok(None),
        false => json_from_js(value, what, true).map(Some),
    }
}

fn to_js(value: &Json) -> JsValue {
    js_sys::JSON::parse(&value.to_string()).expect("serde_json writes JSON that JSON.parse reads")
}

/// `undefined` for nothing.
fn optional_to_js(value: Option<Json>) -> JsValue {
    value.map_or(JsValue::UNDEFINED, |value| to_js(&value))
}

/// Parses the JSON text that `api` builds from stored records. Text that does not parse can only
/// come from a damaged record, so it throws a "damaged" error rather than panic.
fn records_to_js(text: &str) -> Thrown<JsValue> {
    js_sys::JSON::parse(text).map_err(|_| Error::Damaged("a stored record does not hold JSON".into()).into())
}

// The operations, on a `Database` or a `Transaction`. `Db` and `Tx` each call these.

fn insert(on: &impl Operations, collection: &str, id: &str, values: &JsValue) -> Thrown<()> {
    thrown(from_js(values, "a record's values").and_then(|values| on.insert(collection, id, &values)))
}

fn update(on: &impl Operations, collection: &str, id: &str, values: &JsValue) -> Thrown<()> {
    thrown(from_js(values, "a record's values").and_then(|values| on.update(collection, id, &values)))
}

fn get(on: &impl Operations, collection: &str, id: &str) -> Thrown<JsValue> {
    thrown(on.get(collection, id))?.map_or(Ok(JsValue::UNDEFINED), |text| records_to_js(&text))
}

fn query(on: &impl Operations, collection: &str, options: &JsValue) -> Thrown<JsValue> {
    let found = query_from_js(options, "query options").and_then(|options| on.query(collection, options.as_ref()));
    records_to_js(&thrown(found)?)
}

fn count(on: &impl Operations, collection: &str, options: &JsValue) -> Thrown<usize> {
    thrown(query_from_js(options, "query options").and_then(|options| on.count(collection, options.as_ref())))
}

/// A `Map` from each value to its count. The key `undefined` counts records without a single value.
fn count_by(on: &impl Operations, collection: &str, field: &str, options: &JsValue) -> Thrown<js_sys::Map> {
    let counts = query_from_js(options, "countBy options").and_then(|options| on.count_by(collection, field, options.as_ref()));
    let map = js_sys::Map::new();
    for (value, count) in thrown(counts)? {
        let value = match value {
            None => JsValue::UNDEFINED,
            Some(Scalar::Null) => JsValue::NULL,
            Some(Scalar::Bool(value)) => value.into(),
            Some(Scalar::Number(value)) => value.into(),
            Some(Scalar::Text(value)) => value.into(),
        };
        map.set(&value, &JsValue::from_f64(count as f64));
    }
    Ok(map)
}

/// The fields of a record in its text encoding, each as `{ name, stamp, json }`. The stamp is
/// `<counter>.<device>`, and the value is its JSON text. Returns `undefined` for a deleted record.
#[wasm_bindgen(js_name = recordFields, skip_typescript)]
pub fn record_fields(record: &str) -> Thrown<JsValue> {
    thrown(api::record_fields(record)).map(optional_to_js)
}

/// How a record differs between two versions, each in its text encoding or left out if there is
/// none, as `{ before, after, fields }`. `before` and `after` are `"live"`, `"deleted"` or
/// `"absent"`. `fields` maps each field whose value differs to `{ before, after }`.
#[wasm_bindgen(js_name = recordDiff, skip_typescript)]
pub fn record_diff(before: Option<String>, after: Option<String>) -> Thrown<JsValue> {
    Ok(to_js(&thrown(api::record_diff(before.as_deref(), after.as_deref()))?))
}

#[wasm_bindgen(js_name = Db, skip_typescript)]
pub struct WasmDb {
    db: Database,
}

/// One sync on the asking copy, from `startSync` to the `syncStep` that ends it. It holds
/// what this copy has learned of the other copy's tree, and nothing of its own file.
#[wasm_bindgen(js_name = Syncer, skip_typescript)]
pub struct WasmSyncer {
    syncer: Syncer,
}

#[wasm_bindgen(js_class = Syncer)]
impl WasmSyncer {
    /// The request to send next.
    pub fn request(&self) -> JsValue {
        to_js(&self.syncer.request().to_json())
    }
}

/// What a `transaction` function is given. It works only until that function returns.
#[wasm_bindgen(js_name = Tx, skip_typescript)]
pub struct WasmTx {
    tx: Transaction,
}

impl WasmDb {
    /// Wraps a database that Rust opened in the JavaScript class. JavaScript's only way to open one
    /// is the constructor.
    pub fn from_db(db: Db) -> WasmDb {
        WasmDb { db: Database::new(db) }
    }
}

#[wasm_bindgen(js_class = Db)]
impl WasmDb {
    /// Opens the database in a file, and takes ownership of the file's handle. The handle is an OPFS
    /// file's handle, or any object with the methods that `file.rs` calls on one. An empty file
    /// becomes an empty database. `device` names this copy in its writes, and must be unique to it.
    /// Keep it the same on every open where you can, but a change is safe.
    #[wasm_bindgen(constructor)]
    pub fn new(handle: FileSystemSyncAccessHandle, device: &str) -> Thrown<WasmDb> {
        thrown(Db::open_file(File::from_handle(handle, "the file"), device)).map(WasmDb::from_db)
    }

    /// The root hash, as 32 hex characters. Two databases have equal roots exactly when they hold
    /// the same records. `undefined` when empty.
    pub fn root(&self) -> Thrown<Option<String>> {
        thrown(self.db.root())
    }

    /// Calls `run` with a `tx` to read and write through. Then it commits everything `run` wrote as
    /// one commit, and returns what `run` returned. Reads on `tx` see its earlier writes. If `run`
    /// throws, nothing is written and the error is thrown on. `run` must not be async, because a
    /// transaction cannot stay open while other calls run.
    pub fn transaction(&self, run: &js_sys::Function) -> Thrown<JsValue> {
        self.db.transaction(|tx| {
            let returned = run.call1(&JsValue::NULL, &WasmTx { tx: tx.clone() }.into())?;
            let is_thenable = js_sys::Reflect::get(&returned, &"then".into()).is_ok_and(|then| then.is_function());
            if is_thenable {
                // The function goes on running after this throws, and its `tx` calls then throw.
                // Catch the rejection they cause, so that it does not end a Node process as an
                // unhandled rejection. The error below is the one the caller sees.
                ignore_rejection(&returned);
                let message = "a transaction function must not be async: nothing it wrote was committed";
                return Err(Error::Invalid(message.into()).into());
            }
            Ok(returned)
        })
    }

    /// Creates a record from an object. It throws if the ID is already in use or deleted.
    pub fn insert(&self, collection: &str, id: &str, values: JsValue) -> Thrown<()> {
        insert(&self.db, collection, id, &values)
    }

    /// Sets some fields of a live record, leaving the others alone.
    pub fn update(&self, collection: &str, id: &str, values: JsValue) -> Thrown<()> {
        update(&self.db, collection, id, &values)
    }

    /// Deletes a record and retires its ID.
    pub fn delete(&self, collection: &str, id: &str) -> Thrown<()> {
        thrown(self.db.delete(collection, id))
    }

    /// The record's values, or `undefined` if it is missing or deleted.
    pub fn get(&self, collection: &str, id: &str) -> Thrown<JsValue> {
        get(&self.db, collection, id)
    }

    /// `{ kind: "live", values }`, `{ kind: "deleted" }` or `{ kind: "absent" }`.
    pub fn state(&self, collection: &str, id: &str) -> Thrown<JsValue> {
        Ok(to_js(&thrown(self.db.state(collection, id))?))
    }

    /// The matching live records as `{ id, values }`. `options` is `{ where, orderBy, offset, limit }`,
    /// each optional. Without `options`, returns every record in ID order.
    pub fn query(&self, collection: &str, options: JsValue) -> Thrown<JsValue> {
        query(&self.db, collection, &options)
    }

    /// How many records `query` would give for the same `options` without their offset and limit.
    pub fn count(&self, collection: &str, options: JsValue) -> Thrown<usize> {
        count(&self.db, collection, &options)
    }

    /// The names of the collections that anything was ever written to, in order.
    pub fn collections(&self) -> Thrown<Vec<String>> {
        thrown(self.db.collections())
    }

    /// `{ [field]: { counter, device } }`: the stamp each field was last written at.
    pub fn stamps(&self, collection: &str, id: &str) -> Thrown<JsValue> {
        thrown(self.db.stamps(collection, id)).map(optional_to_js)
    }

    #[wasm_bindgen(js_name = deletedIds)]
    pub fn deleted_ids(&self, collection: &str, limit: Option<usize>) -> Thrown<Vec<String>> {
        thrown(self.db.deleted_ids(collection, limit))
    }

    #[wasm_bindgen(js_name = deletedCount)]
    pub fn deleted_count(&self, collection: &str) -> Thrown<usize> {
        thrown(self.db.deleted_count(collection))
    }

    /// The database's whole file, to save elsewhere or to open with `memoryFile`.
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> Thrown<Vec<u8>> {
        thrown(self.db.to_bytes())
    }

    #[wasm_bindgen(js_name = sizeBytes)]
    pub fn size_bytes(&self) -> Thrown<f64> {
        thrown(self.db.size_bytes()).map(|size| size as f64)
    }

    /// A `Map` from each value of `field` to how many matching records hold it. The key `undefined`
    /// counts records without a single value there. `options` is `{ where }`, or left out.
    #[wasm_bindgen(js_name = countBy)]
    pub fn count_by(&self, collection: &str, field: &str, options: JsValue) -> Thrown<js_sys::Map> {
        count_by(&self.db, collection, field, &options)
    }

    /// Merges in every record of another open database that differs from this one's. Returns the
    /// records it changed here as `{ collection, id, before, after }`. `before` and `after` are the
    /// record before and after the merge, each in its text encoding. `before` is left out if this
    /// database did not hold the record.
    #[wasm_bindgen(js_name = mergeFrom)]
    pub fn merge_from(&self, other: &WasmDb) -> Thrown<JsValue> {
        Ok(to_js(&thrown(self.db.merge_from(&other.db))?))
    }

    /// Lists every record that this database and `other` hold differently, in key order, as
    /// `{ collection, id, before, after }`. `before` is this database's record and `after` is the
    /// other's, each in its text encoding, or left out if that database has never held the record.
    /// It reads only the parts of the two files that differ, and changes neither.
    pub fn diff(&self, other: &WasmDb) -> Thrown<JsValue> {
        Ok(to_js(&thrown(self.db.diff(&other.db))?))
    }

    /// Lists the edits that merging `other` into this database would drop, judged against `base`,
    /// where the two last agreed. Each is `{ collection, id, field, base, ours, theirs, kept }` for
    /// a field that both sides set, or `{ collection, id, deletedBy, dropped, kept }` for a record
    /// that one side deleted and the other edited. It changes none of the three databases.
    pub fn conflicts(&self, other: &WasmDb, base: &WasmDb) -> Thrown<JsValue> {
        Ok(to_js(&thrown(self.db.conflicts(&other.db, &base.db))?))
    }

    /// Reads everything in the file and checks it against its hashes. Throws where the file is
    /// damaged.
    pub fn verify(&self) -> Thrown<()> {
        thrown(self.db.verify())
    }

    /// Every record as `{ collection, id, record }`, in key order, with the record in its text
    /// encoding. It reads the whole file.
    pub fn changes(&self) -> Thrown<JsValue> {
        Ok(to_js(&thrown(self.db.changes())?))
    }

    /// Answers a sync request from another copy. It merges in the records the request brings, then
    /// answers with what the request asks for. The answer is
    /// `{ root, nodes, changes, want, gone }`. Each part except the root is left out when empty.
    #[wasm_bindgen(js_name = answerSync)]
    pub fn answer_sync(&self, request: JsValue) -> Thrown<JsValue> {
        let reply = from_js(&request, "a sync request").and_then(|request| self.db.answer_sync(&request));
        Ok(to_js(&thrown(reply)?))
    }

    /// Syncs with the copy that `exchange` reaches. `exchange` takes each request to that copy and
    /// resolves to its `answerSync` reply. `options` is `{ onChange }`, or `undefined`. `onChange` is
    /// called with the records that each answer changed here. Resolves to `{ same }`. An error that
    /// either function throws reaches the caller as it is.
    pub fn sync(&self, exchange: js_sys::Function, options: JsValue) -> js_sys::Promise {
        let db = self.db.clone();
        wasm_bindgen_futures::future_to_promise(async move { sync_with(&db, &exchange, &options).await })
    }

    /// Starts a sync with another copy. Send `syncer.request()` there, and give its answer to
    /// `syncStep`.
    #[wasm_bindgen(js_name = startSync)]
    pub fn start_sync(&self) -> Thrown<WasmSyncer> {
        thrown(self.db.start_sync()).map(|syncer| WasmSyncer { syncer })
    }

    /// Merges in `reply`, the answer to `syncer.request()`. Returns `{ changed, same }`: the
    /// records this answer changed here and, once the sync is over, whether the two copies ended
    /// with the same records. While there is no `same`, send `syncer.request()` again.
    #[wasm_bindgen(js_name = syncStep)]
    pub fn sync_step(&self, syncer: &mut WasmSyncer, reply: JsValue) -> Thrown<JsValue> {
        let step = sync_step(&self.db, &mut syncer.syncer, &reply)?;
        let mut json = json!({ "changed": changed_json(&step.changed) });
        if let Some(same) = step.same {
            json["same"] = same.into();
        }
        Ok(to_js(&json))
    }

    /// Flushes and releases the file, so it can be opened again. The object cannot be used
    /// afterwards.
    pub fn close(self) -> Thrown<()> {
        thrown(self.db.close())
    }
}

/// Runs a whole sync, with an `exchange` that resolves later. The database is not held while
/// `exchange` runs, so other calls can read and write it meanwhile.
async fn sync_with(db: &Database, exchange: &js_sys::Function, options: &JsValue) -> Thrown<JsValue> {
    let on_change = on_change_of(options)?;
    let mut syncer = thrown(db.start_sync())?;
    loop {
        let answer = exchange.call1(&JsValue::UNDEFINED, &to_js(&syncer.request().to_json()))?;
        let reply = JsFuture::from(js_sys::Promise::resolve(&answer)).await?;
        let step = sync_step(db, &mut syncer, &reply)?;
        if let Some(on_change) = &on_change
            && !step.changed.is_empty()
        {
            on_change.call1(&JsValue::UNDEFINED, &to_js(&changed_json(&step.changed)))?;
        }
        if let Some(same) = step.same {
            return Ok(to_js(&json!({ "same": same })));
        }
    }
}

fn changed_json(changed: &[Changed]) -> Json {
    let changed = changed
        .iter()
        .map(|record| json!({ "collection": record.collection, "id": record.id }));
    Json::Array(changed.collect())
}

/// `api::Database::sync_step`, with an answer from JavaScript.
fn sync_step(db: &Database, syncer: &mut Syncer, reply: &JsValue) -> Thrown<SyncStep> {
    thrown(from_js(reply, "a sync reply").and_then(|reply| db.sync_step(syncer, &reply)))
}

/// The `onChange` of a sync's options, if they have one.
fn on_change_of(options: &JsValue) -> Thrown<Option<js_sys::Function>> {
    if options.is_null_or_undefined() {
        return Ok(None);
    }
    let on_change = js_sys::Reflect::get(options, &"onChange".into())?;
    if on_change.is_undefined() {
        return Ok(None);
    }
    match on_change.dyn_into() {
        Ok(on_change) => Ok(Some(on_change)),
        Err(_) => thrown(Err(Error::Invalid("sync's `onChange` must be a function".into()))),
    }
}

#[wasm_bindgen(js_class = Tx)]
impl WasmTx {
    pub fn insert(&self, collection: &str, id: &str, values: JsValue) -> Thrown<()> {
        insert(&self.tx, collection, id, &values)
    }

    pub fn update(&self, collection: &str, id: &str, values: JsValue) -> Thrown<()> {
        update(&self.tx, collection, id, &values)
    }

    pub fn delete(&self, collection: &str, id: &str) -> Thrown<()> {
        thrown(self.tx.delete(collection, id))
    }

    pub fn get(&self, collection: &str, id: &str) -> Thrown<JsValue> {
        get(&self.tx, collection, id)
    }

    pub fn state(&self, collection: &str, id: &str) -> Thrown<JsValue> {
        Ok(to_js(&thrown(self.tx.state(collection, id))?))
    }

    pub fn query(&self, collection: &str, options: JsValue) -> Thrown<JsValue> {
        query(&self.tx, collection, &options)
    }

    pub fn count(&self, collection: &str, options: JsValue) -> Thrown<usize> {
        count(&self.tx, collection, &options)
    }

    pub fn collections(&self) -> Thrown<Vec<String>> {
        thrown(self.tx.collections())
    }

    pub fn stamps(&self, collection: &str, id: &str) -> Thrown<JsValue> {
        thrown(self.tx.stamps(collection, id)).map(optional_to_js)
    }

    #[wasm_bindgen(js_name = deletedIds)]
    pub fn deleted_ids(&self, collection: &str, limit: Option<usize>) -> Thrown<Vec<String>> {
        thrown(self.tx.deleted_ids(collection, limit))
    }

    #[wasm_bindgen(js_name = deletedCount)]
    pub fn deleted_count(&self, collection: &str) -> Thrown<usize> {
        thrown(self.tx.deleted_count(collection))
    }

    #[wasm_bindgen(js_name = countBy)]
    pub fn count_by(&self, collection: &str, field: &str, options: JsValue) -> Thrown<js_sys::Map> {
        count_by(&self.tx, collection, field, &options)
    }
}
