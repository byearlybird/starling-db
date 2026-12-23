// The sync protocol. README.md ("Syncing through a server") gives the overview. The answering copy
// keeps nothing between requests.
//
// For a record that both copies hold, the asking copy sends the outline of its own record. The
// outline is the stamp of each field, which is all that a merge compares (records.rs). The other
// copy answers with the fields that its record wins, and names the fields it wants. So a field
// travels one way, and a field that is the same on both copies does not travel.
//
//   let mut syncer = device.start_sync()?;                  // on the device
//   let same = loop {
//       let reply = server.answer_sync(syncer.request())?;  // on the server, however the request got there
//       let step = device.sync_step(&mut syncer, &reply)?;
//       refresh(step.changed);                              // the records this answer changed here
//       if let Some(same) = step.same { break same }
//   };
//
// `Db::sync` runs that loop for a caller whose way to the other copy is a function. A caller that
// waits for each answer, such as JavaScript's, runs it itself. Every caller's loop is that one, so
// the rules of a sync live in `sync_step` alone.
//
// Every sync does the same thing, whatever either copy holds: compare, trade, and repeat until the
// roots are the same.
// - Compare: fetch the nodes of the other copy's tree that this copy lacks, and list the records that
//   differ, in key order. The nodes and the list each stop at about the size of one message.
// - Trade: fetch and send the records listed.
// What one comparison leaves out, the next one finds, because everything before it is then the same
// on both copies. So a sync holds a few messages' worth of memory, not all that differs.
//
// An answer must bring some of what its request asked for, or say that it is `gone`. An answer that
// brings none is refused. A comparison must get further through the keys than any before it, and
// only `STALLED` in a row may fail to. So no answer can keep a sync asking forever.
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use serde_json::{Value as Json, json};

use crate::db::{Change, Changed, Db};
use crate::hash::{Hash, hex, parse_hex};
use crate::mst::{self, Node, Pointer};
use crate::records;
use crate::{Error, Result};

/// How many comparisons in a row may get no further than an earlier one, before the sync leaves the
/// rest to the next sync. That happens when a copy is written to while they sync.
const STALLED: usize = 4;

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

/// About how large a node's summary is: some thirty keys, each with a hash. It decides how many
/// nodes to ask for at once. Asking for one costs little, so this need not be exact.
const NODE_BYTES: usize = 2048;

/// About how large a record is, before any record has arrived.
const GUESSED_RECORD_BYTES: usize = 256;

/// What an asking copy sends. Each part is optional, and the answering copy handles each one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncRequest {
    /// The root that the asking copy knows. It is its own in the first request, and then the
    /// answering copy's as of the last answer. If the answering copy's root is another, its answer
    /// ends with the summary of its root, if that fits.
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
}

/// What the answering copy sends back to the asking copy.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncReply {
    /// The answering copy's root as it answers, after it merges what the request brought. `None`
    /// if it holds no records.
    pub root: Option<Hash>,
    /// Summaries of the nodes asked for, as many as fit, in the order asked. Then the summary of the
    /// root, if the asking copy does not know it.
    pub nodes: Vec<String>,
    /// Records asked for, as many as fit, in the order asked. For records in `have`, only the
    /// fields that win over the asking copy's record.
    pub changes: Vec<Change>,
    /// The keys in `have` whose record on the asking copy wins some fields, each with the names of
    /// those fields. The asking copy sends them next. An empty list of names asks for a deletion.
    pub want: Vec<(String, Vec<String>)>,
    /// The answering copy no longer holds a node or a record that was asked for. It was written to
    /// after the asking copy read its tree.
    pub gone: bool,
}

/// What one `Db::sync_step` did.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncStep {
    /// The records that this answer changed here. A later step may change one of them again.
    pub changed: Vec<Changed>,
    /// `None` while there is more to do. Once the sync is over, whether the two copies ended with
    /// the same records. If not, one of them was written to while they synced, and several
    /// comparisons in a row got no further. The rest goes with the next sync.
    pub same: Option<bool>,
}

/// A record left to send: whole, or only the fields that the other copy named.
struct Sending {
    key: String,
    fields: Option<Vec<String>>,
}

/// One sync on the asking copy, from `Db::start_sync` to the `Db::sync_step` that ends it. It holds
/// what the asking copy has learned of the other copy's tree, and the records left to trade. It
/// holds nothing of its own file, so the asking copy may be read and written between steps, and may
/// even be closed and opened again.
pub struct Syncer {
    budget_bytes: usize,
    request: SyncRequest,
    /// The nodes of the other copy's tree that this copy lacks, as far as it has fetched them.
    /// Each comparison drops those it no longer needs.
    nodes: HashMap<Hash, Arc<Node>>,
    /// About how large a record is, judging by the last answer that brought any.
    record_bytes: usize,
    /// The records that differ and are left to trade, in key order. `fetch` holds those that only
    /// the other copy holds. `have` holds those that both hold, left to ask which fields win.
    /// `send` holds those left to send.
    fetch: VecDeque<String>,
    have: VecDeque<String>,
    send: VecDeque<Sending>,
    /// The last key of the comparison that got furthest without getting to the end.
    reached: Option<String>,
    /// How many comparisons have started since then.
    stalled: usize,
    over: bool,
}

impl Syncer {
    /// The request to send next.
    pub fn request(&self) -> &SyncRequest {
        &self.request
    }

    /// Whether any records are left to trade.
    fn has_trades(&self) -> bool {
        !(self.fetch.is_empty() && self.have.is_empty() && self.send.is_empty())
    }

    /// Takes in what `reply` brought. It must bring some of what was `asked` for, or say that it is
    /// gone.
    fn take_in(&mut self, asked: &SyncRequest, reply: &SyncReply) -> Result<()> {
        let brought_nodes = self.take_nodes(asked, reply)?;
        let brought_records = self.take_records(reply)?;
        if reply.gone {
            // The other copy was written to, so compare with what it holds now.
            self.fetch.clear();
            self.have.clear();
            self.send.clear();
        } else if !asked.nodes.is_empty() && !brought_nodes {
            return invalid("a sync reply brings none of the nodes asked for");
        } else if !(asked.keys.is_empty() && asked.have.is_empty()) && !brought_records {
            return invalid("a sync reply brings none of the records asked for");
        }
        Ok(())
    }

    /// Takes in the summaries that `reply` brought. Returns whether any was asked for.
    fn take_nodes(&mut self, asked: &SyncRequest, reply: &SyncReply) -> Result<bool> {
        let mut brought = false;
        for summary in &reply.nodes {
            let Some((hash, node)) = mst::parse_summary(summary) else {
                return invalid("a sync reply holds a node summary that does not parse");
            };
            let was_asked = asked.nodes.contains(&hash);
            brought |= was_asked;
            if !was_asked && reply.root != Some(hash) {
                return invalid(format!("a sync reply holds node {}, which was not asked for", hex(&hash)));
            }
            self.nodes.insert(hash, Arc::new(node));
        }
        Ok(brought)
    }

    /// Takes what `reply` answered off the lists of records left to trade. Returns whether it
    /// answered any.
    fn take_records(&mut self, reply: &SyncReply) -> Result<bool> {
        let mut brought = false;
        // Handle `want` before the records. A record where each copy wins some fields is both wanted
        // and brought.
        for (key, names) in &reply.want {
            if settle(&mut self.have, key) {
                brought = true;
                self.send.push_back(Sending {
                    key: key.clone(),
                    fields: Some(names.clone()),
                });
            }
        }
        for change in &reply.changes {
            let key = change.key()?;
            brought |= settle(&mut self.fetch, &key) || settle(&mut self.have, &key);
        }
        if !reply.changes.is_empty() {
            self.record_bytes = reply.changes.iter().map(Change::json_len).sum::<usize>() / reply.changes.len();
        }
        Ok(brought)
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
    /// `{ v, root, nodes, keys, have, changes }`, leaving out each part but `v` that is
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
        })
    }
}

impl SyncReply {
    /// `{ root, nodes, changes, want, gone }`, leaving out each part that is empty except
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
        check_budget(budget_bytes)?;
        Ok(Syncer {
            budget_bytes,
            request: SyncRequest {
                root: self.root(),
                ..SyncRequest::default()
            },
            nodes: HashMap::new(),
            record_bytes: GUESSED_RECORD_BYTES,
            fetch: VecDeque::new(),
            have: VecDeque::new(),
            send: VecDeque::new(),
            reached: None,
            stalled: 0,
            over: false,
        })
    }

    /// Takes the answer to `syncer.request()`, and merges in the records it brought. If the sync is
    /// not over then, send `syncer.request()` again. A sync that fails partway needs no repair:
    /// start another.
    pub fn sync_step(&mut self, syncer: &mut Syncer, reply: &SyncReply) -> Result<SyncStep> {
        if syncer.over {
            return invalid("this sync is over: start another");
        }
        let changed = self.merge(&reply.changes)?;
        // The sync is over, even if this fails, unless there is more to ask.
        syncer.over = true;
        let asked = std::mem::take(&mut syncer.request);
        if self.root() == reply.root {
            return Ok(SyncStep { changed, same: Some(true) });
        }
        syncer.take_in(&asked, reply)?;
        if !syncer.has_trades() {
            // Fetching the nodes for one comparison may take several requests.
            let comparing = !asked.nodes.is_empty() && !reply.gone;
            syncer.stalled += usize::from(!comparing);
            if syncer.stalled <= STALLED {
                self.compare(syncer, reply.root)?;
            }
        }
        if syncer.has_trades() {
            self.trade(syncer)?;
        } else if syncer.request.nodes.is_empty() {
            return Ok(SyncStep {
                changed,
                same: Some(false),
            });
        }
        syncer.request.root = reply.root;
        syncer.over = false;
        Ok(SyncStep { changed, same: None })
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
            gone: false,
        };
        let mut room = Room::new(budget_bytes);

        if !request.nodes.is_empty() {
            let pointers = self.node_pointers()?;
            for hash in &request.nodes {
                let Some(pointer) = pointers.get(hash) else {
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
            if !room.take(change.json_len()) {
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
            // and got none back would have to find the record again in another comparison.
            let want_bytes = trade.want.as_ref().map_or(0, |names| want_json_len(key, names));
            let change_bytes = change.as_ref().map_or(0, Change::json_len);
            if !room.take(want_bytes + change_bytes) {
                break;
            }
            reply.want.extend(trade.want.map(|names| (key.clone(), names)));
            reply.changes.extend(change);
        }

        if request.root != root
            && let Some(summary) = self.root_summary()?
            && room.take(string_json_len(&summary))
        {
            reply.nodes.push(summary);
        }
        Ok(reply)
    }

    /// Asks for the nodes of the other copy's tree, whose root is `theirs`, that this copy lacks.
    /// Once it knows all but those at the bottom, it takes one answer's worth of them at a time,
    /// and lists the records that differ there. It leaves `syncer` with records to trade, or with
    /// nodes to ask for, or with neither if it found no difference.
    fn compare(&mut self, syncer: &mut Syncer, theirs: Option<Hash>) -> Result<()> {
        // Read afresh at each step, because this copy may have been written to since the last step.
        let local = self.node_pointers()?;
        let at_once = syncer.budget_bytes / NODE_BYTES;
        let (missing, all_above_known) = match theirs {
            Some(root) => mst::missing(root, &local, &mut syncer.nodes, at_once)?,
            None => (Vec::new(), true),
        };
        let bottom_fetched = syncer.nodes.values().any(|node| node.level == 0);
        if missing.is_empty() || (all_above_known && bottom_fetched) {
            self.list_differences(syncer, theirs, &local)?;
        }
        if !syncer.has_trades() {
            syncer.request.nodes = missing;
        }
        Ok(())
    }

    /// Lists the records that differ, in key order, as far as the nodes fetched and one message's
    /// worth of keys go.
    fn list_differences(&mut self, syncer: &mut Syncer, theirs: Option<Hash>, local: &HashMap<Hash, Pointer>) -> Result<()> {
        let Syncer { fetch, have, send, .. } = syncer;
        let mut room = Room::new(syncer.budget_bytes);
        let mut last = None;
        let ended = self.diff_remote(local, theirs, &syncer.nodes, &mut |difference| {
            if !room.take(string_json_len(&difference.key)) {
                return false;
            }
            let key = String::from(&*difference.key);
            match (difference.before.is_some(), difference.after.is_some()) {
                (true, true) => have.push_back(key),
                (true, false) => send.push_back(Sending { key, fields: None }),
                (false, _) => fetch.push_back(key),
            }
            last = Some(difference.key);
            true
        })?;
        let last = last.map(|key| String::from(&*key));
        if !ended && last > syncer.reached {
            syncer.reached = last;
            syncer.stalled = 0;
        }
        Ok(())
    }

    /// Builds the next request, as much as fits. It asks for the records left to fetch, asks which
    /// fields each copy wins for records that both have, and sends the records left to send.
    fn trade(&mut self, syncer: &mut Syncer) -> Result<()> {
        let mut room = Room::new(syncer.budget_bytes);
        // Ask for only as many records as an answer is likely to hold.
        let fits = room.left_bytes / syncer.record_bytes;
        let request = &mut syncer.request;
        // Records first, up to half the budget, then keys, then records again in what is left.
        // That way neither waits for the other to finish.
        self.take_sends(&mut syncer.send, &mut room, &mut request.changes, syncer.budget_bytes / 2)?;
        for key in syncer.fetch.iter().take(fits.max(1)) {
            if !room.take(string_json_len(key)) {
                break;
            }
            request.keys.push(key.clone());
        }
        for key in &syncer.have {
            // If this copy lost the record to a crash, it wants every field of it.
            let ours = self.change_at(key)?;
            let outline = records::outline(ours.as_ref().map_or(records::LIVE, |ours| &ours.record))?;
            // `[`, `,` and `]` around the pair.
            if !room.take(string_json_len(key) + string_json_len(&outline) + 3) {
                break;
            }
            request.have.push((key.clone(), outline));
        }
        self.take_sends(&mut syncer.send, &mut room, &mut request.changes, 0)
    }

    /// Moves records from the front of `send` into `changes`, while they fit in `room` and leave
    /// `keep_bytes` of it.
    fn take_sends(&mut self, send: &mut VecDeque<Sending>, room: &mut Room, changes: &mut Vec<Change>, keep_bytes: usize) -> Result<()> {
        while let Some(Sending { key, fields }) = send.front() {
            // A record this copy no longer holds was lost to a crash. The next comparison finds it.
            if let Some(mut change) = self.change_at(key)? {
                if let Some(names) = fields {
                    change.record = records::select(&change.record, names)?;
                }
                let size_bytes = change.json_len();
                let leaves_too_little = room.taken && room.left_bytes.saturating_sub(size_bytes + 1) < keep_bytes;
                if leaves_too_little || !room.take(size_bytes) {
                    break;
                }
                changes.push(change);
            }
            send.pop_front();
        }
        Ok(())
    }

    /// Syncs with the copy that `exchange` reaches. `exchange` takes a request to that copy and
    /// brings back its `answer_sync`. `on_change` is called with the records that each answer changed
    /// here, after they are committed, so a sync that then fails has still told of them. Returns
    /// whether the two copies ended with the same records.
    ///
    /// They end the same unless either copy is written to while they sync, for example by another
    /// device syncing with the same server. Those records go with the next sync.
    pub fn sync(&mut self, exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>, on_change: impl FnMut(Vec<Changed>)) -> Result<bool> {
        self.sync_within(SYNC_BUDGET_BYTES, exchange, on_change)
    }

    /// Like `sync`, with requests of at most `budget_bytes`, for tests. `exchange` must answer
    /// with `answer_sync_within` and the same budget.
    #[doc(hidden)]
    pub fn sync_within(
        &mut self,
        budget_bytes: usize,
        mut exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>,
        mut on_change: impl FnMut(Vec<Changed>),
    ) -> Result<bool> {
        let mut syncer = self.start_sync_within(budget_bytes)?;
        loop {
            let reply = exchange(syncer.request())?;
            let step = self.sync_step(&mut syncer, &reply)?;
            if !step.changed.is_empty() {
                on_change(step.changed);
            }
            if let Some(same) = step.same {
                return Ok(same);
            }
        }
    }
}
