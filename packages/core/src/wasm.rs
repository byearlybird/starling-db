// `Db` as a JavaScript class. Values cross between Rust and JavaScript as JSON. A Rust transaction
// borrows its database, and JavaScript cannot hold a borrow between calls. So while a `transaction`
// function runs, its transaction sits suspended in `Inner` (`Tx::suspend`). Each call on `tx`
// resumes it, does its work and suspends it again.
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use serde_json::{Value as Json, json};
use wasm_bindgen::prelude::*;

use crate::db::{Change, ChangeDiff, Changed, Conflict, Db, State, Tx};
use crate::file::{File, FileSystemSyncAccessHandle};
use crate::hash::hex;
use crate::query::{Filter, Query, Scalar};
use crate::records::{self, Field, Record, Stamp};
use crate::slots::Suspended;
use crate::sync::{SyncReply, SyncRequest, SyncSession, SyncStep};
use crate::{Error, Result};

struct Inner {
    db: Db,
    /// The transaction a `transaction` function is running in, and its number.
    open: Option<(u32, Suspended)>,
    /// How many transactions `transaction` has begun. The number tells one transaction's `tx` from
    /// an earlier one's.
    begun: u32,
}

// wasm-bindgen would declare every value that crosses as `any`. Instead, wasm.d.ts declares the
// classes, generic over the app's collections. So each item below skips its own declaration.
#[wasm_bindgen(typescript_custom_section)]
const DECLARATIONS: &str = include_str!("wasm.d.ts");

#[wasm_bindgen(js_name = Db, skip_typescript)]
pub struct WasmDb {
    inner: Rc<RefCell<Inner>>,
}

/// One sync on the asking copy, between `askSync` and its last `finishSync`. It holds what this copy
/// has learned of the other copy's tree, and nothing of its own file.
#[wasm_bindgen(js_name = SyncSession, skip_typescript)]
pub struct WasmSyncSession {
    session: SyncSession,
}

#[wasm_bindgen(js_class = SyncSession)]
impl WasmSyncSession {
    pub fn request(&self) -> JsValue {
        to_js(&self.session.request().to_json())
    }
}

/// What a `transaction` function is given. It works only until that function returns.
#[wasm_bindgen(js_name = Tx, skip_typescript)]
pub struct WasmTx {
    /// Weak, so a `tx` that JavaScript still holds does not keep a closed database's file open.
    inner: Weak<RefCell<Inner>>,
    number: u32,
}

fn thrown(error: Error) -> JsError {
    JsError::new(&error.to_string())
}

fn invalid<T>(message: &str) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

/// Converts a JavaScript value to the JSON it stringifies to. `what` names the value in the error
/// for a value that JSON cannot hold, such as `undefined` or a function.
fn from_js(value: &JsValue, what: &str) -> Result<Json> {
    let not_json = || Error::Invalid(format!("{what} must be a value JSON can hold"));
    let text = js_sys::JSON::stringify(value)
        .map_err(|_| not_json())?
        .as_string()
        .ok_or_else(not_json)?;
    serde_json::from_str(&text).map_err(|_| not_json())
}

fn to_js(value: &Json) -> JsValue {
    js_sys::JSON::parse(&value.to_string()).expect("serde_json writes JSON that JSON.parse reads")
}

// The operations, on a transaction. `Db` runs each in a transaction of its own. `Tx` runs each in
// the open transaction.

fn insert(tx: &mut Tx, collection: &str, id: &str, values: &JsValue) -> Result<()> {
    tx.insert(collection, id, from_js(values, "a record's values")?)
}

fn update(tx: &mut Tx, collection: &str, id: &str, values: &JsValue) -> Result<()> {
    tx.update(collection, id, from_js(values, "a record's values")?)
}

fn get(tx: &mut Tx, collection: &str, id: &str) -> Result<JsValue> {
    let values = tx.get(collection, id)?;
    Ok(values.map_or(JsValue::UNDEFINED, |values| to_js(&Json::Object(values))))
}

fn state(tx: &mut Tx, collection: &str, id: &str) -> Result<JsValue> {
    Ok(to_js(&match tx.state(collection, id)? {
        State::Live(values) => json!({ "kind": "live", "values": values }),
        State::Deleted => json!({ "kind": "deleted" }),
        State::Absent => json!({ "kind": "absent" }),
    }))
}

/// `{ [field]: { counter, device } }`, or `undefined` for a record that is missing or deleted.
fn stamps(tx: &mut Tx, collection: &str, id: &str) -> Result<JsValue> {
    let Some(stamps) = tx.stamps(collection, id)? else {
        return Ok(JsValue::UNDEFINED);
    };
    let stamps = stamps
        .into_iter()
        .map(|(name, stamp)| (name, json!({ "counter": stamp.counter, "device": stamp.device })));
    Ok(to_js(&Json::Object(stamps.collect())))
}

/// The fields of a record in its text encoding, each as `{ name, stamp, json }`. The stamp is
/// `<counter>.<device>`, and the value is its JSON text. Returns `undefined` for a deleted record.
#[wasm_bindgen(js_name = recordFields, skip_typescript)]
pub fn record_fields(record: &str) -> std::result::Result<JsValue, JsError> {
    let fields = match records::decode(record).map_err(thrown)? {
        Record::Deleted => return Ok(JsValue::UNDEFINED),
        Record::Live(fields) => fields,
    };
    let fields = fields
        .iter()
        .map(|(name, field)| json!({ "name": name, "stamp": field.stamp.to_string(), "json": field.value.to_string() }));
    Ok(to_js(&Json::Array(fields.collect())))
}

/// How a record differs between two versions, each in its text encoding or left out if there is
/// none, as `{ before, after, fields }`. `before` and `after` are `"live"`, `"deleted"` or
/// `"absent"`. `fields` maps each field whose value differs to `{ before, after }`.
#[wasm_bindgen(js_name = recordDiff, skip_typescript)]
pub fn record_diff(before: Option<String>, after: Option<String>) -> std::result::Result<JsValue, JsError> {
    let comparison = records::compare(before.as_deref(), after.as_deref()).map_err(thrown)?;
    Ok(to_js(&comparison.to_json()))
}

/// The text encoding of a live record with these fields, each as `recordFields` gives them.
#[wasm_bindgen(js_name = recordText, skip_typescript)]
pub fn record_text(fields: JsValue) -> std::result::Result<String, JsError> {
    let encode = || {
        let Json::Array(fields) = from_js(&fields, "a record's fields")? else {
            return invalid("a record's fields must be an array");
        };
        let mut record = std::collections::BTreeMap::new();
        for field in &fields {
            let (Some(name), Some(stamp), Some(json)) = (field["name"].as_str(), field["stamp"].as_str(), field["json"].as_str()) else {
                return invalid("a record's field needs a string `name`, `stamp` and `json`");
            };
            let Some(stamp) = Stamp::parse(stamp) else {
                return invalid("a field's stamp must be <counter>.<device>");
            };
            let Ok(value) = serde_json::from_str(json) else {
                return invalid("a field's json must be JSON text");
            };
            record.insert(name.to_owned(), Field { stamp, value });
        }
        let text = records::encode(&Record::Live(record));
        // Refuses a field name or device that no store would write.
        records::check(&text)?;
        Ok(text)
    };
    encode().map_err(thrown)
}

fn query_options(options: &JsValue) -> Result<Query> {
    match options.is_undefined() {
        true => Ok(Query::default()),
        false => Query::parse(&from_js(options, "query options")?),
    }
}

/// Reads `{ where }`, the only option that `countBy` takes.
fn count_by_filter(options: &Json) -> Result<Option<Filter>> {
    let Json::Object(options) = options else {
        return Err(Error::Invalid("countBy options must be an object".into()));
    };
    if let Some(name) = options.keys().find(|name| *name != "where") {
        return Err(Error::Invalid(format!("unknown countBy option {name:?}")));
    }
    options.get("where").map(Filter::parse).transpose()
}

fn query(tx: &mut Tx, collection: &str, options: &JsValue) -> Result<JsValue> {
    let found = tx.query(collection, &query_options(options)?)?;
    let found = found.into_iter().map(|record| json!({ "id": record.id, "values": record.values }));
    Ok(to_js(&Json::Array(found.collect())))
}

fn count_by(tx: &mut Tx, collection: &str, field: &str, options: &JsValue) -> Result<js_sys::Map> {
    let filter = match options.is_undefined() {
        true => None,
        false => count_by_filter(&from_js(options, "countBy options")?)?,
    };
    let map = js_sys::Map::new();
    for (value, count) in tx.count_by(collection, field, filter.as_ref())? {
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

fn changed_to_js(changed: &[Changed]) -> JsValue {
    let changed = changed
        .iter()
        .map(|record| json!({ "collection": record.collection, "id": record.id }));
    to_js(&Json::Array(changed.collect()))
}

impl WasmDb {
    /// The database, for a call made on `Db` itself. It is refused while a `transaction` function
    /// runs. A second transaction would not see the first one's writes, and could not commit
    /// beside it.
    fn db(&self) -> Result<std::cell::RefMut<'_, Db>> {
        let inner = self.inner.borrow_mut();
        if inner.open.is_some() {
            return invalid("a transaction is running: inside its function, use the `tx` it is given");
        }
        Ok(std::cell::RefMut::map(inner, |inner| &mut inner.db))
    }

    fn commit<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> std::result::Result<T, JsError> {
        let commit = || {
            let mut db = self.db()?;
            let mut tx = db.begin();
            let result = run(&mut tx)?;
            tx.commit()?;
            Ok(result)
        };
        commit().map_err(thrown)
    }

    fn read<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> std::result::Result<T, JsError> {
        self.db().and_then(|mut db| run(&mut db.begin())).map_err(thrown)
    }

    /// Wraps a database that Rust opened in the JavaScript class. JavaScript's only way to open one
    /// is the constructor.
    pub fn from_db(db: Db) -> WasmDb {
        let inner = Inner { db, open: None, begun: 0 };
        WasmDb {
            inner: Rc::new(RefCell::new(inner)),
        }
    }
}

#[wasm_bindgen(js_class = Db)]
impl WasmDb {
    /// Opens the database in a file, and takes ownership of the file's handle. The handle is an OPFS
    /// file's handle, or any object with the methods that `file.rs` calls on one. An empty file
    /// becomes an empty database. `device` names this copy in its writes, and must be unique to it.
    /// Keep it the same on every open where you can, but a change is safe.
    #[wasm_bindgen(constructor)]
    pub fn new(handle: FileSystemSyncAccessHandle, device: &str) -> std::result::Result<WasmDb, JsError> {
        let db = Db::open_file(File::from_handle(handle, "the file"), device).map_err(thrown)?;
        Ok(WasmDb::from_db(db))
    }

    /// The root hash, as 32 hex characters. Two databases have equal roots exactly when they hold
    /// the same records. `undefined` when empty.
    pub fn root(&self) -> Option<String> {
        self.inner.borrow().db.root().map(|root| hex(&root))
    }

    /// Calls `run` with a `tx` to read and write through. Then it commits everything `run` wrote as
    /// one commit, and returns what `run` returned. Reads on `tx` see its earlier writes. If `run`
    /// throws, nothing is written and the error is thrown on. `run` must not be async, because a
    /// transaction cannot stay open while other calls run.
    pub fn transaction(&self, run: &js_sys::Function) -> std::result::Result<JsValue, JsValue> {
        let number = {
            let mut inner = self.inner.borrow_mut();
            if inner.open.is_some() {
                return Err(thrown(Error::Invalid("a transaction is already running; they do not nest".into())).into());
            }
            inner.begun += 1;
            let suspended = inner.db.begin().suspend();
            inner.open = Some((inner.begun, suspended));
            inner.begun
        };
        let tx = WasmTx {
            inner: Rc::downgrade(&self.inner),
            number,
        };
        // No borrow is held here. `run` reaches the database through `tx`.
        let returned = run.call1(&JsValue::NULL, &tx.into());

        let mut inner = self.inner.borrow_mut();
        let (_, suspended) = inner.open.take().expect("only this call closes the transaction it opened");
        let returned = returned?; // thrown on, with the transaction dropped
        let is_thenable = js_sys::Reflect::get(&returned, &"then".into()).is_ok_and(|then| then.is_function());
        if is_thenable {
            let message = "a transaction function must not be async: nothing it wrote was committed";
            return Err(thrown(Error::Invalid(message.into())).into());
        }
        let committed = inner.db.resume(suspended).and_then(Tx::commit);
        committed.map_err(thrown)?;
        Ok(returned)
    }

    /// Creates a record from an object. It throws if the ID is already in use or deleted.
    pub fn insert(&self, collection: &str, id: &str, values: JsValue) -> std::result::Result<(), JsError> {
        self.commit(|tx| insert(tx, collection, id, &values))
    }

    /// Sets some fields of a live record, leaving the others alone.
    pub fn update(&self, collection: &str, id: &str, values: JsValue) -> std::result::Result<(), JsError> {
        self.commit(|tx| update(tx, collection, id, &values))
    }

    /// Deletes a record and retires its ID.
    pub fn delete(&self, collection: &str, id: &str) -> std::result::Result<(), JsError> {
        self.commit(|tx| tx.delete(collection, id))
    }

    /// Makes many writes in one call and one commit, all or none. `writes` is an array of
    /// `{ op: "insert" | "update", collection, id, values }` and `{ op: "delete", collection, id }`.
    pub fn write(&self, writes: JsValue) -> std::result::Result<(), JsError> {
        self.commit(|tx| {
            let Json::Array(writes) = from_js(&writes, "writes")? else {
                return invalid("writes must be an array");
            };
            writes.iter().try_for_each(|write| tx.apply(write))
        })
    }

    /// The record's values, or `undefined` if it is missing or deleted.
    pub fn get(&self, collection: &str, id: &str) -> std::result::Result<JsValue, JsError> {
        self.read(|tx| get(tx, collection, id))
    }

    /// `{ kind: "live", values }`, `{ kind: "deleted" }` or `{ kind: "absent" }`.
    pub fn state(&self, collection: &str, id: &str) -> std::result::Result<JsValue, JsError> {
        self.read(|tx| state(tx, collection, id))
    }

    /// The matching live records as `{ id, values }`. `options` is `{ where, orderBy, offset, limit }`,
    /// each optional. Without `options`, returns every record in ID order.
    pub fn query(&self, collection: &str, options: JsValue) -> std::result::Result<JsValue, JsError> {
        self.read(|tx| query(tx, collection, &options))
    }

    /// How many records `query` would give for the same `options` without their offset and limit.
    pub fn count(&self, collection: &str, options: JsValue) -> std::result::Result<usize, JsError> {
        self.read(|tx| tx.count(collection, &query_options(&options)?))
    }

    /// The names of the collections that anything was ever written to, in order.
    pub fn collections(&self) -> std::result::Result<Vec<String>, JsError> {
        self.read(|tx| tx.collections())
    }

    /// `{ [field]: { counter, device } }`: the stamp each field was last written at.
    pub fn stamps(&self, collection: &str, id: &str) -> std::result::Result<JsValue, JsError> {
        self.read(|tx| stamps(tx, collection, id))
    }

    #[wasm_bindgen(js_name = deletedIds)]
    pub fn deleted_ids(&self, collection: &str, limit: Option<usize>) -> std::result::Result<Vec<String>, JsError> {
        self.read(|tx| tx.deleted_ids(collection, limit))
    }

    #[wasm_bindgen(js_name = deletedCount)]
    pub fn deleted_count(&self, collection: &str) -> std::result::Result<usize, JsError> {
        self.read(|tx| tx.deleted_count(collection))
    }

    /// The database's whole file, to save elsewhere or to open with `memoryFile`.
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> std::result::Result<Vec<u8>, JsError> {
        self.db().and_then(|db| db.to_bytes()).map_err(thrown)
    }

    #[wasm_bindgen(js_name = sizeBytes)]
    pub fn size_bytes(&self) -> std::result::Result<f64, JsError> {
        self.db().and_then(|db| db.size_bytes()).map(|size| size as f64).map_err(thrown)
    }

    /// A `Map` from each value of `field` to how many matching records hold it. The key `undefined`
    /// counts records without a single value there. `options` is `{ where }`, or left out.
    #[wasm_bindgen(js_name = countBy)]
    pub fn count_by(&self, collection: &str, field: &str, options: JsValue) -> std::result::Result<js_sys::Map, JsError> {
        self.read(|tx| count_by(tx, collection, field, &options))
    }

    /// Merges in every record of another open database that differs from this one's. Returns the
    /// records it changed here as `{ collection, id, before, after }`. `before` and `after` are the
    /// record before and after the merge, each in its text encoding. `before` is left out if this
    /// database did not hold the record.
    #[wasm_bindgen(js_name = mergeFrom)]
    pub fn merge_from(&self, other: &WasmDb) -> std::result::Result<JsValue, JsError> {
        if Rc::ptr_eq(&self.inner, &other.inner) {
            return Ok(js_sys::Array::new().into()); // a database holds nothing that differs from itself
        }
        let merge = || self.db()?.merge_from(&mut *other.db()?);
        let changed = merge().map_err(thrown)?;
        Ok(to_js(&changed.iter().map(ChangeDiff::to_json).collect()))
    }

    /// Lists every record that this database and `other` hold differently, in key order, as
    /// `{ collection, id, before, after }`. `before` is this database's record and `after` is the
    /// other's, each in its text encoding, or left out if that database has never held the record.
    /// It reads only the parts of the two files that differ, and changes neither.
    pub fn diff(&self, other: &WasmDb) -> std::result::Result<JsValue, JsError> {
        if Rc::ptr_eq(&self.inner, &other.inner) {
            return Ok(js_sys::Array::new().into()); // a database holds nothing that differs from itself
        }
        let diff = || self.db()?.diff_changes(&mut *other.db()?);
        let differences = diff().map_err(thrown)?;
        Ok(to_js(&differences.iter().map(ChangeDiff::to_json).collect()))
    }

    /// Lists the edits that merging `other` into this database would drop, judged against `base`,
    /// where the two last agreed. Each is `{ collection, id, field, base, ours, theirs, kept }` for
    /// a field that both sides set, or `{ collection, id, deletedBy, dropped, kept }` for a record
    /// that one side deleted and the other edited. It changes none of the three databases.
    pub fn conflicts(&self, other: &WasmDb, base: &WasmDb) -> std::result::Result<JsValue, JsError> {
        let distinct = |a: &WasmDb, b: &WasmDb| !Rc::ptr_eq(&a.inner, &b.inner);
        if !(distinct(self, other) && distinct(self, base) && distinct(other, base)) {
            return Err(JsError::new("conflicts needs three different databases"));
        }
        let conflicts = || self.db()?.conflicts(&mut *other.db()?, &mut *base.db()?);
        let conflicts = conflicts().map_err(thrown)?;
        Ok(to_js(&conflicts.iter().map(Conflict::to_json).collect()))
    }

    /// Reads everything in the file and checks it against its hashes. Throws where the file is
    /// damaged.
    pub fn verify(&self) -> std::result::Result<(), JsError> {
        self.db().and_then(|db| db.verify()).map_err(thrown)
    }

    /// One record as `merge` takes it, `{ collection, id, record }`, or `undefined` if this
    /// database has never held it.
    pub fn change(&self, collection: &str, id: &str) -> std::result::Result<JsValue, JsError> {
        let change = self.db().and_then(|mut db| db.change(collection, id)).map_err(thrown)?;
        Ok(change.map_or(JsValue::UNDEFINED, |change| to_js(&change.to_json())))
    }

    /// Every record as `merge` takes it, in key order. It reads the whole file.
    pub fn changes(&self) -> std::result::Result<JsValue, JsError> {
        let changes = self.db().and_then(|mut db| db.changes()).map_err(thrown)?;
        Ok(to_js(&Json::Array(changes.iter().map(Change::to_json).collect())))
    }

    /// Merges changes from another database in one commit. Changes may come in any order, any
    /// number of times. A change is `{ collection, id, record }`, with the record in its text
    /// encoding. Returns the records it changed here as `{ collection, id }`.
    pub fn merge(&self, changes: JsValue) -> std::result::Result<JsValue, JsError> {
        let merge = || {
            let Json::Array(changes) = from_js(&changes, "changes")? else {
                return invalid("changes must be an array");
            };
            let changes = changes.iter().map(Change::from_json).collect::<Result<Vec<_>>>()?;
            self.db()?.merge(&changes)
        };
        merge().map(|changed| changed_to_js(&changed)).map_err(thrown)
    }

    /// Answers a sync request from another copy. It merges in the records the request brings, then
    /// answers with what the request asks for. The answer is
    /// `{ root, nodes, changes, want, after, gone }`.
    /// Each part except the root is left out when empty.
    #[wasm_bindgen(js_name = answerSync)]
    pub fn answer_sync(&self, request: JsValue) -> std::result::Result<JsValue, JsError> {
        let answer = || {
            let request = SyncRequest::from_json(&from_js(&request, "a sync request")?)?;
            self.db()?.answer_sync(&request)
        };
        answer().map(|reply| to_js(&reply.to_json())).map_err(thrown)
    }

    /// Starts a sync with another copy. Send `session.request()` there, and finish with its answer.
    #[wasm_bindgen(js_name = askSync)]
    pub fn ask_sync(&self) -> std::result::Result<WasmSyncSession, JsError> {
        let asked = self.db().and_then(|mut db| db.ask_sync());
        asked.map(|session| WasmSyncSession { session }).map_err(thrown)
    }

    /// Merges in `reply`, the answer to `session.request()`, and returns `{ changed, next }`.
    /// `changed` is the records it changed here. `next` is the next request to send and finish the
    /// same way, or "same" or "differ".
    #[wasm_bindgen(js_name = finishSync)]
    pub fn finish_sync(&self, session: &mut WasmSyncSession, reply: JsValue) -> std::result::Result<JsValue, JsError> {
        let mut finish = || {
            let reply = SyncReply::from_json(&from_js(&reply, "a sync reply")?)?;
            self.db()?.finish_sync(&mut session.session, &reply)
        };
        let (changed, step) = finish().map_err(thrown)?;
        let next = match step {
            SyncStep::Send => to_js(&session.session.request().to_json()),
            SyncStep::Same => "same".into(),
            SyncStep::Differ => "differ".into(),
        };
        let result = js_sys::Object::new();
        js_sys::Reflect::set(&result, &"changed".into(), &changed_to_js(&changed)).expect("a plain object takes any property");
        js_sys::Reflect::set(&result, &"next".into(), &next).expect("a plain object takes any property");
        Ok(result.into())
    }

    /// Flushes and releases the file, so it can be opened again. The object cannot be used
    /// afterwards.
    pub fn close(self) -> std::result::Result<(), JsError> {
        let inner = Rc::try_unwrap(self.inner).ok().expect("only `Db` holds its database strongly");
        inner.into_inner().db.close().map_err(thrown)
    }
}

impl WasmTx {
    /// Resumes the open transaction for `run`, then suspends it again with what `run` wrote.
    fn within<T>(&self, run: impl FnOnce(&mut Tx) -> Result<T>) -> std::result::Result<T, JsError> {
        let ended = "this transaction has ended: a `tx` works only until its function returns";
        let within = || {
            let Some(inner) = self.inner.upgrade() else { return invalid(ended) };
            let mut inner = inner.borrow_mut();
            let inner = &mut *inner;
            let suspended = match inner.open.take() {
                Some((number, suspended)) if number == self.number => suspended,
                other => {
                    inner.open = other; // another transaction's, which is left as it was
                    return invalid(ended);
                }
            };
            let mut tx = inner.db.resume(suspended)?;
            let result = run(&mut tx);
            // A write that was refused changed nothing, so the transaction goes on either way.
            inner.open = Some((self.number, tx.suspend()));
            result
        };
        within().map_err(thrown)
    }
}

#[wasm_bindgen(js_class = Tx)]
impl WasmTx {
    pub fn insert(&self, collection: &str, id: &str, values: JsValue) -> std::result::Result<(), JsError> {
        self.within(|tx| insert(tx, collection, id, &values))
    }

    pub fn update(&self, collection: &str, id: &str, values: JsValue) -> std::result::Result<(), JsError> {
        self.within(|tx| update(tx, collection, id, &values))
    }

    pub fn delete(&self, collection: &str, id: &str) -> std::result::Result<(), JsError> {
        self.within(|tx| tx.delete(collection, id))
    }

    pub fn get(&self, collection: &str, id: &str) -> std::result::Result<JsValue, JsError> {
        self.within(|tx| get(tx, collection, id))
    }

    pub fn state(&self, collection: &str, id: &str) -> std::result::Result<JsValue, JsError> {
        self.within(|tx| state(tx, collection, id))
    }

    pub fn query(&self, collection: &str, options: JsValue) -> std::result::Result<JsValue, JsError> {
        self.within(|tx| query(tx, collection, &options))
    }

    pub fn count(&self, collection: &str, options: JsValue) -> std::result::Result<usize, JsError> {
        self.within(|tx| tx.count(collection, &query_options(&options)?))
    }

    pub fn collections(&self) -> std::result::Result<Vec<String>, JsError> {
        self.within(|tx| tx.collections())
    }

    pub fn stamps(&self, collection: &str, id: &str) -> std::result::Result<JsValue, JsError> {
        self.within(|tx| stamps(tx, collection, id))
    }

    #[wasm_bindgen(js_name = deletedIds)]
    pub fn deleted_ids(&self, collection: &str, limit: Option<usize>) -> std::result::Result<Vec<String>, JsError> {
        self.within(|tx| tx.deleted_ids(collection, limit))
    }

    #[wasm_bindgen(js_name = deletedCount)]
    pub fn deleted_count(&self, collection: &str) -> std::result::Result<usize, JsError> {
        self.within(|tx| tx.deleted_count(collection))
    }

    #[wasm_bindgen(js_name = countBy)]
    pub fn count_by(&self, collection: &str, field: &str, options: JsValue) -> std::result::Result<js_sys::Map, JsError> {
        self.within(|tx| count_by(tx, collection, field, &options))
    }
}
