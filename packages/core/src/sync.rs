// The sync protocol. README.md ("Syncing through a server") gives the overview. The answering copy
// keeps nothing between requests.
//
// For a record that both copies hold, the asking copy sends the outline of its own record. The
// outline is the stamp of each field, which is all that a merge compares (records.rs). The other
// copy answers with the fields that its record wins, and names the fields it wants. So a field
// travels one way, and a field that is the same on both copies does not travel.
//
//   let mut syncer = device.start_sync()?;                  // on the device
//   let synced = loop {
//       let reply = server.answer_sync(syncer.request())?;  // on the server, however the request got there
//       if let Some(synced) = device.sync_step(&mut syncer, &reply)? { break synced }
//   };
//
// `Db::sync` runs that loop for a caller whose way to the other copy is a function. A caller that
// waits for each answer, such as JavaScript's, runs it itself. Every caller's loop is that one, so
// the rules of a whole sync (its rounds, and which records it changed) live in `sync_step` alone.
//
// A sync runs in rounds. Each round is one `SyncSession`, from `ask_sync` to the `finish_sync` that
// says `Same` or `Differ`. A round ends in `Differ` when a copy was written to during it, and then
// the sync asks again, up to `ROUNDS` times.
//
// An answer must bring some of what its request asked for, or say that it is `gone`. An answer that
// brings none is refused, so no answer can keep a sync asking forever.
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use serde_json::{Value as Json, json};

use crate::db::{Change, Changed, Db};
use crate::hash::{Hash, hex, parse_hex};
use crate::mst::{self, Node};
use crate::records;
use crate::{Error, Result};

/// How many times one sync compares the two copies before it leaves the rest to the next sync.
const ROUNDS: usize = 4;

/// The version of the sync messages that this copy writes, and the latest that it reads. A request
/// says its version in `v`.
pub const SYNC_VERSION: u64 = 1;

/// The most bytes of JSON that any one request or answer of a sync takes. A record too large to
/// fit travels alone, in a message as large as the record.
pub const SYNC_BUDGET_BYTES: usize = 512 * 1024;

/// The smallest budget that the tests may sync within, to make a sync take many steps. A node's
/// summary should fit in one answer. A summary of a few hundred keys is rare but not unheard of.
#[doc(hidden)]
pub const MIN_SYNC_BUDGET_BYTES: usize = 32 * 1024;

/// The most that a request or answer takes besides its records, nodes and keys.
const ENVELOPE_BYTES: usize = 256;

/// About how large a node's summary is, before any summary has arrived. That is some thirty keys,
/// each with a hash.
const GUESSED_SUMMARY_BYTES: usize = 2048;

/// What an asking copy sends. Each part is optional, and the answering copy handles each one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncRequest {
    /// The asking copy's root, in the first request. If the answering copy's root differs, its
    /// answer starts with the summary of its root.
    pub root: Option<Hash>,
    /// Nodes of the answering copy's tree whose summaries the asking copy wants.
    pub nodes: Vec<Hash>,
    /// Records the asking copy wants, by their keys in the tree.
    pub keys: Vec<String>,
    /// Records that both copies hold and that differ. Each is a key with the outline of the asking
    /// copy's record. The answering copy sends the fields that its own record wins, and wants the
    /// fields that the other record wins.
    pub have: Vec<(String, String)>,
    /// Records the asking copy sends, for the answering copy to merge in first.
    pub changes: Vec<Change>,
    /// Asks for every record after this key in the tree, in key order, as many as fit. `Some("")`
    /// asks from the first record.
    pub after: Option<String>,
}

/// What the answering copy sends back to the asking copy.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncReply {
    /// The answering copy's root as it answers, after it merges what the request brought. `None`
    /// if it holds no records.
    pub root: Option<Hash>,
    /// Summaries of the nodes asked for, as many as fit, in the order asked.
    pub nodes: Vec<String>,
    /// Records asked for, as many as fit, in the order asked. For records in `have`, only the
    /// fields that win over the asking copy's record.
    pub changes: Vec<Change>,
    /// The keys in `have` whose record on the asking copy wins some fields, each with the names of
    /// those fields. The asking copy sends them next. An empty list of names asks for a deletion.
    pub want: Vec<(String, Vec<String>)>,
    /// The key of the last record sent, to ask after next. It is set when the request asked for
    /// every record after a key and not all of them fit.
    pub after: Option<String>,
    /// The answering copy no longer holds a node or a record that was asked for. It was written to
    /// after the asking copy read its tree.
    pub gone: bool,
}

/// How the asking copy stands after an answer.
#[derive(Clone, Debug, PartialEq)]
pub enum SyncStep {
    /// There is more to do. Send `SyncSession::request`, and finish with its answer as before.
    Send,
    /// Both hold the same records.
    Same,
    /// The copies still differ, because one of them was written to while they synced. Ask again.
    Differ,
}

/// What `Db::sync` did.
#[derive(Clone, Debug, PartialEq)]
pub struct Synced {
    /// The records the answers changed here, in key order.
    pub changed: Vec<Changed>,
    /// Whether the two copies ended with the same records. If not, one of them was written to
    /// while they synced, each time they compared. The rest goes with the next sync.
    pub same: bool,
}

/// One sync on the asking copy, from `Db::ask_sync` to `SyncStep::Same` or `Differ`. It holds what
/// the asking copy has learned of the other copy's tree, and the keys left to fetch and send. It
/// holds nothing of its own file, because the asking copy may be written to between steps.
pub struct SyncSession {
    budget_bytes: usize,
    request: SyncRequest,
    phase: Phase,
}

enum Phase {
    /// The first request asked how the other copy's root stands.
    Start,
    /// This copy had no records, and takes the other copy's records a page at a time.
    Fetch,
    /// The other copy has no records, so this copy sends its records a page at a time. The records
    /// after `after` go next.
    Send {
        after: Option<String>,
    },
    /// Fetching the nodes of the other copy's tree that this copy does not hold. `fetched_bytes`
    /// counts the bytes of JSON their summaries took.
    Compare {
        root: Hash,
        fetched: HashMap<Hash, Arc<Node>>,
        fetched_bytes: usize,
    },
    /// The records that differ are known, in key order. `fetch` holds those that only the other
    /// copy holds. `have` holds those that both copies hold, left to ask which fields win. `send`
    /// holds those left to send.
    Exchange {
        fetch: VecDeque<String>,
        have: VecDeque<String>,
        send: VecDeque<Sending>,
    },
    /// Nothing is left to ask for or to send. The answer in flight tells how the copies stand.
    Settle,
    Over,
}

/// A record left to send: whole, or only the fields that the other copy named.
struct Sending {
    key: String,
    fields: Option<Vec<String>>,
}

/// What an answer leaves to ask: the next request and the phase it is sent in. `None` once nothing
/// is left to fetch or send.
type Turn = Option<(Phase, SyncRequest)>;

impl SyncSession {
    /// The request to send next.
    pub fn request(&self) -> &SyncRequest {
        &self.request
    }
}

/// One whole sync on the asking copy, from `Db::start_sync` to the `Db::sync_step` that returns
/// what it did. It runs rounds of `SyncSession` until the copies are the same, or until `ROUNDS`
/// rounds have run. Like a session, it holds nothing of its own file, so the asking copy may be
/// read and written between steps, and may even be closed and opened again.
pub struct Syncer {
    session: SyncSession,
    rounds: usize,
    changed: BTreeSet<Changed>,
}

impl Syncer {
    /// The request to send next.
    pub fn request(&self) -> &SyncRequest {
        self.session.request()
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

fn string_json_len(text: &str) -> usize {
    serde_json::to_string(text).expect("strings serialize").len()
}

fn check_budget(budget_bytes: usize) -> Result<()> {
    if budget_bytes < MIN_SYNC_BUDGET_BYTES {
        return invalid(format!("a sync budget must be at least {MIN_SYNC_BUDGET_BYTES} bytes"));
    }
    Ok(())
}

/// Counts what goes into one request or answer against its budget. Once something is refused,
/// everything after it is refused too. So what fits is always a run from the start of what was
/// asked. The first thing is never refused. Something too large for any message travels in a
/// message of its own, because it could not travel otherwise. Without this, a copy that held it
/// could sync nothing after it.
struct Room {
    left_bytes: usize,
    taken: bool,
    full: bool,
}

impl Room {
    fn new(budget_bytes: usize) -> Room {
        Room {
            left_bytes: budget_bytes.saturating_sub(ENVELOPE_BYTES),
            taken: false,
            full: false,
        }
    }

    /// Whether `size_bytes` more fits. If it fits, this counts it.
    fn take(&mut self, size_bytes: usize) -> bool {
        // One more for the comma before it.
        let size_bytes = size_bytes + 1;
        if self.full {
            return false;
        }
        if size_bytes <= self.left_bytes || !self.taken {
            self.left_bytes = self.left_bytes.saturating_sub(size_bytes);
            self.taken = true;
            return true;
        }
        self.full = true;
        false
    }

    /// Like `take`, for a record. But it refuses a record that is not the first thing taken and
    /// would leave less than `keep_bytes`.
    fn take_change(&mut self, change: &Change, keep_bytes: usize) -> bool {
        let size_bytes = change.json_len();
        if self.taken && self.left_bytes.saturating_sub(size_bytes + 1) < keep_bytes {
            return false;
        }
        self.take(size_bytes)
    }
}

fn want_json_len(key: &str, names: &[String]) -> usize {
    r#"[,[]],"#.len() + string_json_len(key) + names.iter().map(|name| string_json_len(name) + 1).sum::<usize>()
}

fn changes_to_json(changes: &[Change]) -> Json {
    Json::Array(changes.iter().map(Change::to_json).collect())
}

fn changes_from_json(json: &Json, of: &str) -> Result<Vec<Change>> {
    match &json["changes"] {
        Json::Null => Ok(Vec::new()),
        Json::Array(changes) => changes.iter().map(Change::from_json).collect(),
        _ => invalid(format!("{of}'s `changes` must be an array")),
    }
}

fn have_from_json(json: &Json) -> Result<Vec<(String, String)>> {
    let pair = |pair: &Json| match pair.as_array()?.as_slice() {
        [Json::String(key), Json::String(outline)] => Some((key.clone(), outline.clone())),
        _ => None,
    };
    let pairs = match &json["have"] {
        Json::Null => return Ok(Vec::new()),
        Json::Array(pairs) => pairs.iter().map(pair).collect(),
        _ => None,
    };
    pairs.ok_or_else(|| Error::Invalid("a sync request's `have` must be an array of [key, outline]".into()))
}

fn want_from_json(json: &Json) -> Result<Vec<(String, Vec<String>)>> {
    let pair = |pair: &Json| match pair.as_array()?.as_slice() {
        [Json::String(key), Json::Array(names)] => {
            let names = names.iter().map(|name| name.as_str().map(String::from)).collect::<Option<_>>()?;
            Some((key.clone(), names))
        }
        _ => None,
    };
    let pairs = match &json["want"] {
        Json::Null => return Ok(Vec::new()),
        Json::Array(pairs) => pairs.iter().map(pair).collect(),
        _ => None,
    };
    pairs.ok_or_else(|| Error::Invalid("a sync reply's `want` must be an array of [key, [field names]]".into()))
}

fn strings_from_json(json: &Json, name: &str, of: &str) -> Result<Vec<String>> {
    let items = match &json[name] {
        Json::Null => return Ok(Vec::new()),
        Json::Array(items) => items.iter().map(|item| item.as_str().map(String::from)).collect(),
        _ => None,
    };
    items.ok_or_else(|| Error::Invalid(format!("{of}'s `{name}` must be an array of strings")))
}

/// Takes `key` out of `queue`, and returns whether it was there.
fn settle(queue: &mut VecDeque<String>, key: &str) -> bool {
    // Answers come in the order asked, so the key is nearly always the first.
    if queue.front().is_some_and(|first| first == key) {
        queue.pop_front();
        return true;
    }
    let before = queue.len();
    queue.retain(|asked| asked != key);
    queue.len() < before
}

fn optional_string(json: &Json, name: &str, of: &str) -> Result<Option<String>> {
    match &json[name] {
        Json::Null => Ok(None),
        Json::String(text) => Ok(Some(text.clone())),
        _ => invalid(format!("{of}'s `{name}` must be a string")),
    }
}

fn optional_hash(json: &Json, name: &str, of: &str) -> Result<Option<Hash>> {
    optional_string(json, name, of)?
        .map(|text| parse_hex(text.as_bytes()).ok_or_else(|| Error::Invalid(format!("{of}'s `{name}` must be 32 hex characters"))))
        .transpose()
}

fn hashes_to_json(hashes: &[Hash]) -> Json {
    hashes.iter().map(hex).collect::<String>().into()
}

fn hashes_from_json(json: &Json, name: &str, of: &str) -> Result<Vec<Hash>> {
    let Some(text) = optional_string(json, name, of)? else {
        return Ok(Vec::new());
    };
    let hashes = if text.len() % 32 == 0 {
        text.as_bytes().chunks(32).map(parse_hex).collect()
    } else {
        None
    };
    hashes.ok_or_else(|| Error::Invalid(format!("{of}'s `{name}` must be hashes of 32 hex characters each, in one string")))
}

impl Change {
    /// `{ collection, id, record }`, with the record in its text encoding.
    pub fn to_json(&self) -> Json {
        json!({ "collection": self.collection, "id": self.id, "record": self.record })
    }

    /// Reads a change from its JSON form.
    ///
    /// Fails with [`Error::Invalid`] when the JSON is not a change.
    pub fn from_json(json: &Json) -> Result<Change> {
        let text = |name: &str| {
            json[name]
                .as_str()
                .ok_or_else(|| Error::Invalid(format!("a change needs a string `{name}`")))
        };
        Ok(Change {
            collection: text("collection")?.into(),
            id: text("id")?.into(),
            // Not parsed here. A merge checks the record's text, as it does for every record from
            // another store.
            record: text("record")?.into(),
        })
    }

    fn key(&self) -> Result<String> {
        records::record_key(&self.collection, &self.id)
    }

    fn json_len(&self) -> usize {
        r#"{"collection":,"id":,"record":}"#.len()
            + string_json_len(&self.collection)
            + string_json_len(&self.id)
            + string_json_len(&self.record)
    }
}

/// Fails with `Error::Invalid` if a record or an outline that the request brings is not one. This
/// is checked before anything is merged, so the copy that answers can tell a bad request, which is
/// the asking copy's fault, from damage in its own file, which fails with `Error::Damaged`.
fn check_records(request: &SyncRequest) -> Result<()> {
    let bad = |key: &str, problem: Error| match problem {
        Error::Damaged(problem) => Error::Invalid(format!("a sync request brought {key} as {problem}")),
        other => other,
    };
    for change in &request.changes {
        records::check(&change.record).map_err(|problem| bad(&format!("{}/{}", change.collection, change.id), problem))?;
    }
    for (key, outline) in &request.have {
        records::outline(outline).map_err(|problem| bad(key, problem))?;
    }
    Ok(())
}

impl SyncRequest {
    /// `{ v, root, nodes, keys, have, changes, after }`, leaving out each part but `v` that is
    /// empty. `v` is `SYNC_VERSION`. The root is 32 hex characters. `nodes` is one string, with 32
    /// hex characters per hash. `have` is an array of `[key, outline]`.
    pub fn to_json(&self) -> Json {
        let mut json = json!({ "v": SYNC_VERSION });
        if let Some(root) = &self.root {
            json["root"] = hex(root).into();
        }
        if !self.nodes.is_empty() {
            json["nodes"] = hashes_to_json(&self.nodes);
        }
        if !self.keys.is_empty() {
            json["keys"] = self.keys.clone().into();
        }
        if !self.have.is_empty() {
            json["have"] = self.have.iter().map(|(key, outline)| json!([key, outline])).collect();
        }
        if !self.changes.is_empty() {
            json["changes"] = changes_to_json(&self.changes);
        }
        if let Some(after) = &self.after {
            json["after"] = after.clone().into();
        }
        json
    }

    /// Reads a request from its JSON. Fails with `Error::Version` for a request of a later version
    /// than `SYNC_VERSION`, and with `Error::Invalid` for anything else that is not a request.
    pub fn from_json(json: &Json) -> Result<SyncRequest> {
        const OF: &str = "a sync request";
        if !json.is_object() {
            return invalid("a sync request must be an object");
        }
        match json["v"].as_u64() {
            Some(1..=SYNC_VERSION) => {}
            Some(version) if version > SYNC_VERSION => {
                return Err(Error::Version(format!(
                    "this sync request is version {version}, and this copy reads up to version {SYNC_VERSION}: update the copy that answers"
                )));
            }
            _ => return invalid("a sync request's `v` must be a whole number, 1 or more"),
        }
        Ok(SyncRequest {
            root: optional_hash(json, "root", OF)?,
            nodes: hashes_from_json(json, "nodes", OF)?,
            keys: strings_from_json(json, "keys", OF)?,
            have: have_from_json(json)?,
            changes: changes_from_json(json, OF)?,
            after: optional_string(json, "after", OF)?,
        })
    }
}

impl SyncReply {
    /// `{ root, nodes, changes, want, after, gone }`, leaving out each part that is empty except
    /// the root. The root is `null` when the copy holds no records. So no other JSON, such as the
    /// body of a server's error, reads as the answer of a copy with no records. `want` is an array
    /// of `[key, [field names]]`.
    pub fn to_json(&self) -> Json {
        let mut json = json!({ "root": self.root.as_ref().map(hex) });
        if !self.nodes.is_empty() {
            json["nodes"] = self.nodes.clone().into();
        }
        if !self.changes.is_empty() {
            json["changes"] = changes_to_json(&self.changes);
        }
        if !self.want.is_empty() {
            json["want"] = self.want.iter().map(|(key, names)| json!([key, names])).collect();
        }
        if let Some(after) = &self.after {
            json["after"] = after.clone().into();
        }
        if self.gone {
            json["gone"] = true.into();
        }
        json
    }

    /// Reads a reply from its JSON form.
    ///
    /// Fails with [`Error::Invalid`] when the JSON is not a reply.
    pub fn from_json(json: &Json) -> Result<SyncReply> {
        const OF: &str = "a sync reply";
        if !json.is_object() {
            return invalid("a sync reply must be an object");
        }
        if json.get("root").is_none() {
            return invalid("a sync reply needs a `root`: null from a copy with no records");
        }
        let gone = match &json["gone"] {
            Json::Null => false,
            Json::Bool(gone) => *gone,
            _ => return invalid("a sync reply's `gone` must be true or false"),
        };
        Ok(SyncReply {
            root: optional_hash(json, "root", OF)?,
            nodes: strings_from_json(json, "nodes", OF)?,
            changes: changes_from_json(json, OF)?,
            want: want_from_json(json)?,
            after: optional_string(json, "after", OF)?,
            gone,
        })
    }
}

impl Db {
    /// Starts a sync with another copy. Send `syncer.request()` to the other copy, and give its
    /// answer to `sync_step`. Use it when the answers come back later, and `sync` otherwise.
    pub fn start_sync(&mut self) -> Result<Syncer> {
        self.start_sync_within(SYNC_BUDGET_BYTES)
    }

    /// Like `start_sync`, with requests of at most `budget_bytes`, for tests. The answering copy
    /// must answer with `answer_sync_within` and the same budget.
    #[doc(hidden)]
    pub fn start_sync_within(&mut self, budget_bytes: usize) -> Result<Syncer> {
        Ok(Syncer {
            session: self.ask_sync_within(budget_bytes)?,
            rounds: 1,
            changed: BTreeSet::new(),
        })
    }

    /// Takes the answer to `syncer.request()`, and merges in the records it brought. Returns `None`
    /// while there is more to do: send `syncer.request()` again. Returns what the sync did once it
    /// is over. A sync that fails partway needs no repair: start another.
    pub fn sync_step(&mut self, syncer: &mut Syncer, reply: &SyncReply) -> Result<Option<Synced>> {
        let (changed, step) = self.finish_sync(&mut syncer.session, reply)?;
        syncer.changed.extend(changed);
        let same = match step {
            SyncStep::Send => return Ok(None),
            SyncStep::Same => true,
            SyncStep::Differ if syncer.rounds < ROUNDS => {
                // A copy was written to during the round, so compare again.
                syncer.session = self.ask_sync_within(syncer.session.budget_bytes)?;
                syncer.rounds += 1;
                return Ok(None);
            }
            SyncStep::Differ => false,
        };
        Ok(Some(Synced {
            changed: std::mem::take(&mut syncer.changed).into_iter().collect(),
            same,
        }))
    }

    /// Starts one round of a sync, for tests that step through rounds. Apps use `start_sync`.
    #[doc(hidden)]
    pub fn ask_sync(&mut self) -> Result<SyncSession> {
        self.ask_sync_within(SYNC_BUDGET_BYTES)
    }

    /// Like `ask_sync`, with requests of at most `budget_bytes`.
    #[doc(hidden)]
    pub fn ask_sync_within(&mut self, budget_bytes: usize) -> Result<SyncSession> {
        check_budget(budget_bytes)?;
        let (phase, request) = match self.root() {
            // With nothing to compare, take everything.
            None => (
                Phase::Fetch,
                SyncRequest {
                    after: Some(String::new()),
                    ..SyncRequest::default()
                },
            ),
            Some(root) => (
                Phase::Start,
                SyncRequest {
                    root: Some(root),
                    ..SyncRequest::default()
                },
            ),
        };
        Ok(SyncSession {
            budget_bytes,
            request,
            phase,
        })
    }

    /// Answers a request on the copy that was asked. It merges in the records the request brings,
    /// then answers with what the request asks for, as much as fits in 512 KB. This is all this
    /// copy does for a sync, and it keeps nothing about who asked.
    pub fn answer_sync(&mut self, request: &SyncRequest) -> Result<SyncReply> {
        self.answer_sync_within(request, SYNC_BUDGET_BYTES)
    }

    /// Like `answer_sync`, with an answer of at most `budget_bytes`, for tests.
    #[doc(hidden)]
    pub fn answer_sync_within(&mut self, request: &SyncRequest, budget_bytes: usize) -> Result<SyncReply> {
        check_budget(budget_bytes)?;
        check_records(request)?;
        self.merge(&request.changes)?;
        let root = self.root();
        let mut reply = SyncReply {
            root,
            nodes: Vec::new(),
            changes: Vec::new(),
            want: Vec::new(),
            after: None,
            gone: false,
        };
        let mut room = Room::new(budget_bytes);

        let mut wanted = Vec::new();
        if let (Some(theirs), Some(ours)) = (request.root, root)
            && theirs != ours
        {
            wanted.push(ours);
        }
        wanted.extend(&request.nodes);
        if !wanted.is_empty() {
            let pointers = self.node_pointers()?;
            for hash in wanted {
                let Some(pointer) = pointers.get(&hash) else {
                    reply.gone = true;
                    continue;
                };
                let summary = self.summary(pointer)?;
                if !room.take(string_json_len(&summary)) {
                    break;
                }
                reply.nodes.push(summary);
            }
        }

        for key in &request.keys {
            if records::parse_record_key(key).is_none() {
                return invalid(format!("{key:?} is not the key of a record"));
            }
            let Some(change) = self.change_at(key)? else {
                reply.gone = true;
                continue;
            };
            if !room.take_change(&change, 0) {
                break;
            }
            reply.changes.push(change);
        }

        for (key, theirs) in &request.have {
            let Some((collection, id)) = records::parse_record_key(key) else {
                return invalid(format!("{key:?} is not the key of a record"));
            };
            // If this copy does not hold the record after all, it wants every field of it.
            let ours = self.change_at(key)?;
            let ours = ours.as_ref().map_or(records::LIVE, |ours| &ours.record);
            let trade = records::trade(ours, theirs)?;
            let change = trade.send.map(|record| Change {
                collection: collection.into(),
                id: id.into(),
                record,
            });
            // Take both the want and the change, or neither. An asking copy that sent its fields
            // and got none back would end the sync with the copies still apart.
            let want_bytes = trade.want.as_ref().map_or(0, |names| want_json_len(key, names));
            let change_bytes = change.as_ref().map_or(0, Change::json_len);
            if !room.take(want_bytes + change_bytes) {
                break;
            }
            reply.want.extend(trade.want.map(|names| (key.clone(), names)));
            reply.changes.extend(change);
        }

        if let Some(after) = &request.after {
            let start = (!after.is_empty()).then_some(after.as_str());
            let (page, ended) = self.page_after(start, &mut room)?;
            if !ended {
                reply.after = Some(match page.last() {
                    Some(last) => last.key()?,
                    None => after.clone(),
                });
            }
            reply.changes.extend(page);
        }
        Ok(reply)
    }

    /// This copy's records after the tree key `after`, or from the first if `None`, in key order.
    /// Returns as many as `room` has space for, and whether they reached the last record.
    fn page_after(&mut self, after: Option<&str>, room: &mut Room) -> Result<(Vec<Change>, bool)> {
        let mut page = Vec::new();
        let ended = self.changes_after(after, &mut |change| {
            let fits = room.take_change(&change, 0);
            if fits {
                page.push(change);
            }
            Ok(fits)
        })?;
        Ok((page, ended))
    }

    /// Takes the answer to `session.request()` on the asking copy. It merges in the records the
    /// answer brought. It returns the records that changed here and what is left of the round.
    /// For tests that step through rounds. Apps use `sync_step`.
    #[doc(hidden)]
    pub fn finish_sync(&mut self, session: &mut SyncSession, reply: &SyncReply) -> Result<(Vec<Changed>, SyncStep)> {
        if matches!(session.phase, Phase::Over) {
            return invalid("this sync is over: start another");
        }
        let changed = self.merge(&reply.changes)?;
        // The session is over unless the answer leaves more to ask.
        let phase = std::mem::replace(&mut session.phase, Phase::Over);
        let asked = std::mem::take(&mut session.request);
        if reply.gone {
            return Ok((changed, SyncStep::Differ));
        }
        let step = match self.next_turn(session.budget_bytes, phase, &asked, reply)? {
            Some((phase, request)) => {
                session.phase = phase;
                session.request = request;
                SyncStep::Send
            }
            None if self.root() == reply.root => SyncStep::Same,
            None => SyncStep::Differ,
        };
        Ok((changed, step))
    }

    fn next_turn(&mut self, budget_bytes: usize, phase: Phase, asked: &SyncRequest, reply: &SyncReply) -> Result<Turn> {
        match phase {
            Phase::Over => unreachable!("finish_sync refuses a session that is over"),
            Phase::Start => {
                if self.root() == reply.root {
                    return Ok(None);
                }
                match reply.root {
                    None => self.send_page(budget_bytes, None),
                    Some(root) => self.compare(budget_bytes, root, HashMap::new(), 0, &[root], reply),
                }
            }
            Phase::Fetch => {
                let Some(after) = &reply.after else {
                    return Ok(None);
                };
                if Some(after) <= asked.after.as_ref() {
                    return invalid("a sync reply brings no records after the key asked after");
                }
                let request = SyncRequest {
                    after: Some(after.clone()),
                    ..SyncRequest::default()
                };
                Ok(Some((Phase::Fetch, request)))
            }
            Phase::Send { after } => self.send_page(budget_bytes, after),
            Phase::Settle => Ok(None),
            Phase::Compare {
                root,
                fetched,
                fetched_bytes,
            } => {
                if reply.nodes.is_empty() {
                    return invalid("a sync reply brings none of the nodes asked for");
                }
                self.compare(budget_bytes, root, fetched, fetched_bytes, &asked.nodes, reply)
            }
            Phase::Exchange {
                mut fetch,
                mut have,
                mut send,
            } => {
                let mut answered = false;
                // Handle `want` before the records. A record where each copy wins some fields is
                // both wanted and brought.
                for (key, names) in &reply.want {
                    if settle(&mut have, key) {
                        answered = true;
                        send.push_back(Sending {
                            key: key.clone(),
                            fields: Some(names.clone()),
                        });
                    }
                }
                for change in &reply.changes {
                    let key = change.key()?;
                    answered |= settle(&mut fetch, &key) | settle(&mut have, &key);
                }
                if !(asked.keys.is_empty() && asked.have.is_empty()) && !answered {
                    return invalid("a sync reply brings none of the records asked for");
                }
                self.exchange(budget_bytes, fetch, have, send)
            }
        }
    }

    /// The next page of this copy's records, those after `after`, for a copy that had no records.
    fn send_page(&mut self, budget_bytes: usize, after: Option<String>) -> Result<Turn> {
        let (changes, ended) = self.page_after(after.as_deref(), &mut Room::new(budget_bytes))?;
        let phase = if ended {
            Phase::Settle
        } else {
            Phase::Send {
                after: match changes.last() {
                    Some(last) => Some(last.key()?),
                    None => after,
                },
            }
        };
        let request = SyncRequest {
            changes,
            ..SyncRequest::default()
        };
        Ok(Some((phase, request)))
    }

    /// Takes in the summaries that `reply` brought of the nodes `asked` for. Then it asks for the
    /// next nodes of the other copy's tree that this copy does not hold. Once it has them all, it
    /// works out the records that differ.
    fn compare(
        &mut self,
        budget_bytes: usize,
        root: Hash,
        mut fetched: HashMap<Hash, Arc<Node>>,
        mut fetched_bytes: usize,
        asked: &[Hash],
        reply: &SyncReply,
    ) -> Result<Turn> {
        let asked: HashSet<&Hash> = asked.iter().collect();
        for summary in &reply.nodes {
            let Some((hash, node)) = mst::parse_summary(summary) else {
                return invalid("a sync reply holds a node summary that does not parse");
            };
            if !asked.contains(&hash) {
                return invalid(format!("a sync reply holds node {}, which was not asked for", hex(&hash)));
            }
            fetched.insert(hash, Arc::new(node));
            fetched_bytes += summary.len() + 3; // its quotes and the comma before it
        }

        // Read afresh at each step, because this copy may have been written to since the last step.
        let local = self.node_pointers()?;
        let mut missing = mst::missing(root, &local, &fetched)?;
        if !missing.is_empty() {
            // Ask for only as many as an answer is likely to hold, judging by the summaries so far.
            // The rest would be asked for again next time anyway.
            let summary_bytes = fetched_bytes.checked_div(fetched.len()).unwrap_or(GUESSED_SUMMARY_BYTES).max(1);
            let fits = Room::new(budget_bytes).left_bytes / summary_bytes;
            missing.truncate(fits.max(1));
            let phase = Phase::Compare {
                root,
                fetched,
                fetched_bytes,
            };
            let request = SyncRequest {
                nodes: missing,
                ..SyncRequest::default()
            };
            return Ok(Some((phase, request)));
        }

        let differences = self.diff_remote(&local, Some(root), &fetched)?;
        let (mut fetch, mut have, mut send) = (VecDeque::new(), VecDeque::new(), VecDeque::new());
        for difference in differences {
            let key = String::from(&*difference.key);
            match (difference.before.is_some(), difference.after.is_some()) {
                (true, true) => have.push_back(key),
                (true, false) => send.push_back(Sending { key, fields: None }),
                (false, _) => fetch.push_back(key),
            }
        }
        self.exchange(budget_bytes, fetch, have, send)
    }

    /// Builds the next request, as much as fits. It asks for the records left to fetch, asks which
    /// fields each copy wins for records that both have, and sends the records left to send.
    fn exchange(
        &mut self,
        budget_bytes: usize,
        mut fetch: VecDeque<String>,
        mut have: VecDeque<String>,
        mut send: VecDeque<Sending>,
    ) -> Result<Turn> {
        if fetch.is_empty() && have.is_empty() && send.is_empty() {
            return Ok(None);
        }
        let mut room = Room::new(budget_bytes);
        let mut request = SyncRequest::default();
        // Records first, up to half the budget, then keys, then records again in what is left.
        // That way neither waits for the other to finish.
        self.take_sends(&mut send, &mut room, &mut request.changes, budget_bytes / 2)?;
        for key in &fetch {
            if !room.take(string_json_len(key)) {
                break;
            }
            request.keys.push(key.clone());
        }
        let mut lost = Vec::new();
        for key in &have {
            // A record this copy no longer holds was lost to a crash. It is fetched like any other.
            let Some(ours) = self.change_at(key)? else {
                lost.push(key.clone());
                continue;
            };
            let outline = records::outline(&ours.record)?;
            // `[`, `,` and `]` around the pair.
            if !room.take(string_json_len(key) + string_json_len(&outline) + 3) {
                break;
            }
            request.have.push((key.clone(), outline));
        }
        for key in lost {
            settle(&mut have, &key);
            fetch.push_back(key);
        }
        self.take_sends(&mut send, &mut room, &mut request.changes, 0)?;
        Ok(Some((Phase::Exchange { fetch, have, send }, request)))
    }

    /// Moves records from the front of `send` into `changes`, while they fit in `room` and leave
    /// `keep_bytes` of it.
    fn take_sends(&mut self, send: &mut VecDeque<Sending>, room: &mut Room, changes: &mut Vec<Change>, keep_bytes: usize) -> Result<()> {
        while let Some(Sending { key, fields }) = send.front() {
            // A record this copy no longer holds was lost to a crash. The next sync settles it.
            if let Some(mut change) = self.change_at(key)? {
                if let Some(names) = fields {
                    change.record = records::select(&change.record, names)?;
                }
                if !room.take_change(&change, keep_bytes) {
                    break;
                }
                changes.push(change);
            }
            send.pop_front();
        }
        Ok(())
    }

    /// Syncs with the copy that `exchange` reaches. `exchange` takes a request to that copy and
    /// brings back its `answer_sync`. Returns the records the answers changed here, and whether the
    /// two copies ended with the same records.
    ///
    /// They end the same unless either copy is written to while they sync, for example by another
    /// device syncing with the same server. Those records go with the next sync.
    pub fn sync(&mut self, exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>) -> Result<Synced> {
        self.sync_within(SYNC_BUDGET_BYTES, exchange)
    }

    /// Like `sync`, with requests of at most `budget_bytes`, for tests. `exchange` must answer
    /// with `answer_sync_within` and the same budget.
    #[doc(hidden)]
    pub fn sync_within(&mut self, budget_bytes: usize, mut exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>) -> Result<Synced> {
        let mut syncer = self.start_sync_within(budget_bytes)?;
        loop {
            let reply = exchange(syncer.request())?;
            if let Some(synced) = self.sync_step(&mut syncer, &reply)? {
                return Ok(synced);
            }
        }
    }
}
