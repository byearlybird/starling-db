// Syncing one copy with another, such as a device with a server's copy: the rules both sides
// follow, and the JSON a request and its answer travel as. The answering copy keeps nothing between
// requests, and neither copy remembers the other between syncs.
//
// The two compare the trees their records are held in, from the root down. A node's hash covers
// every record under it, so a node of the other copy's tree that this copy also holds is skipped
// unread, with everything under it. The asking copy fetches the other nodes, a level at a time,
// as summaries: the keys and the hashes of the values and children, never the records. Once it has
// them all, it works out exactly which records differ, as `Db::merge_from` does for two local
// copies. A record only one copy holds goes to the other. For a record both hold, the asking copy
// sends the outline of its own: the stamp of each field, which is all a merge compares
// (records.rs). The other copy answers with the fields its record wins, and names the fields it
// wants. So a field travels one way, and one that is the same on both copies does not travel.
//
//   let mut session = device.ask_sync()?;                    // on the device
//   loop {
//       let reply = server.answer_sync(session.request())?; // on the server, however the request got there
//       let (changed, step) = device.finish_sync(&mut session, &reply)?;
//       if step != SyncStep::Send { break }                 // `Same`, or `Differ`: ask again
//   }
//
// `Db::sync_with` does all of it for a caller whose way to the other copy is a function.
//
// An answer must bring some of what its request asked for, or say that it is `gone`: one that
// brings none is refused, so no answer can keep a sync asking for ever.
//
// Every request and every answer fits in 512 KB of JSON. What does not fit is asked for again in
// the next request, so the answering copy need not remember it. The one exception is a record
// larger than that: it travels in a message of its own, as large as it is.
// Two cases skip the comparing: a copy with no records fetches every record a page at a time, and
// one that finds the other has none sends all of its own the same way.
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use serde_json::{Value as Json, json};

use crate::db::{Change, Changed, Db};
use crate::hash::{Hash, hex, parse_hex};
use crate::mst::{self, Node};
use crate::records;
use crate::{Error, Result};

/// How many times `sync_with` compares the two copies before leaving the rest to the next sync.
const ROUNDS: usize = 4;

/// The most bytes of JSON any one request or answer of a sync takes. A record too large to fit
/// in that travels alone, in a message as large as it is.
pub const SYNC_BUDGET_BYTES: usize = 512 * 1024;

/// The smallest budget the tests may sync within, to make a sync take many steps. A node's
/// summary should fit in one answer, and one of a few hundred keys is rare but not unheard of.
#[doc(hidden)]
pub const MIN_SYNC_BUDGET_BYTES: usize = 32 * 1024;

/// What a request or answer takes besides its records, nodes and keys, at most.
const ENVELOPE_BYTES: usize = 256;

/// About how large a node's summary is, before any has arrived: some thirty keys, each with a hash.
const GUESSED_SUMMARY_BYTES: usize = 2048;

/// What an asking copy sends. Each part is optional, and the answering copy deals with each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncRequest {
    /// The asking copy's root, in the first request: if the answering copy's differs, its answer
    /// starts with the summary of its root.
    pub root: Option<Hash>,
    /// Nodes of the answering copy's tree whose summaries the asking copy wants.
    pub nodes: Vec<Hash>,
    /// Records the asking copy wants, by their keys in the tree.
    pub keys: Vec<String>,
    /// Records both copies hold and that differ: each key with the outline of the asking copy's
    /// record. The answering copy sends the fields its own wins, and wants those the other wins.
    pub have: Vec<(String, String)>,
    /// Records the asking copy sends, for the answering copy to merge in first.
    pub changes: Vec<Change>,
    /// Asks for every record after this key in the tree, in key order, as many as fit: `Some("")`
    /// from the first.
    pub after: Option<String>,
}

/// What an asking copy is answered with.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncReply {
    /// The answering copy's root as it answers, after merging what the request brought: `None`
    /// if it holds no records.
    pub root: Option<Hash>,
    /// Summaries of the nodes asked for, as many as fit, in the order asked.
    pub nodes: Vec<String>,
    /// Records asked for, as many as fit, in the order asked. Of those in `have`, only the fields
    /// that win over the asking copy's.
    pub changes: Vec<Change>,
    /// The keys in `have` whose record on the asking copy wins some fields, each with those
    /// fields' names: it sends them next. No names asks for a deletion.
    pub want: Vec<(String, Vec<String>)>,
    /// When the request asked for every record after a key and not all of them fit: the key of the
    /// last one sent, to ask after next.
    pub after: Option<String>,
    /// The answering copy no longer holds a node or a record asked for: it was written to since
    /// the asking copy read its tree.
    pub gone: bool,
}

/// How the asking copy stands after an answer.
#[derive(Clone, Debug, PartialEq)]
pub enum SyncStep {
    /// There is more to do: send `SyncSession::request` and finish with its answer as before.
    Send,
    /// Both hold the same records.
    Same,
    /// They differ still, as one of them was written to while they synced: ask again.
    Differ,
}

/// What `Db::sync_with` did.
#[derive(Clone, Debug, PartialEq)]
pub struct Synced {
    /// The records the answers changed here, in key order.
    pub changed: Vec<Changed>,
    /// Whether the two copies ended with the same records. If not, one of them was written to
    /// while they synced, each time they compared: the rest goes with the next sync.
    pub same: bool,
}

/// One sync on the asking copy, from `Db::ask_sync` to `SyncStep::Same` or `Differ`. It holds what
/// the asking copy has learned of the other's tree, and the keys left to fetch and send, but nothing
/// of its own file: the asking copy may be written to between steps.
pub struct SyncSession {
    budget_bytes: usize,
    request: SyncRequest,
    phase: Phase,
}

enum Phase {
    /// The first request asked how the other copy's root stands.
    Start,
    /// This copy had no records, and takes the other's a page at a time.
    Fetch,
    /// The other copy has no records, and is sent this one's a page at a time: those after `after`
    /// next.
    Send {
        after: Option<String>,
    },
    /// Fetching the nodes of the other copy's tree that this one does not hold, with the bytes of
    /// JSON their summaries took.
    Compare {
        root: Hash,
        fetched: HashMap<Hash, Rc<Node>>,
        fetched_bytes: usize,
    },
    /// The records that differ are known, in key order: those only the other copy holds, left to
    /// `fetch`; those both `have`, left to ask which fields win; and those left to `send`.
    Exchange {
        fetch: VecDeque<String>,
        have: VecDeque<String>,
        send: VecDeque<Sending>,
    },
    /// Nothing is left to ask for or to send: the answer in flight tells how the copies stand.
    Settle,
    Over,
}

/// A record left to send: whole, or only the fields the other copy named.
struct Sending {
    key: String,
    fields: Option<Vec<String>>,
}

/// What an answer leaves to ask: the next request and the phase it is sent in, or `None` once
/// nothing is left to fetch or send.
type Turn = Option<(Phase, SyncRequest)>;

impl SyncSession {
    /// The request to send next.
    pub fn request(&self) -> &SyncRequest {
        &self.request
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

/// Counts what is put into one request or answer against its budget. Once something is refused,
/// all that follows is too, so what fits is always a run from the start of what was asked. The
/// first thing is never refused: what is too large for any message travels in one of its own, as
/// it could not travel otherwise, and a copy that held it could then sync nothing after it.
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

    /// Whether `size_bytes` more fits, counting it if so.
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

    /// `take`, for a record, unless it is not the first thing taken and would leave less than
    /// `keep_bytes`.
    fn take_change(&mut self, change: &Change, keep_bytes: usize) -> bool {
        let size_bytes = change.json_len();
        if self.taken && self.left_bytes.saturating_sub(size_bytes + 1) < keep_bytes {
            return false;
        }
        self.take(size_bytes)
    }
}

/// What a `want` of these field names takes as JSON.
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

/// Takes `key` out of `queue`, and says whether it was there.
fn settle(queue: &mut VecDeque<String>, key: &str) -> bool {
    // Answered in the order asked, so nearly always the first.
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

/// Hashes as one string, 32 hex characters each.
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
    /// `{ collection, id, record }`, the record in its text encoding.
    pub fn to_json(&self) -> Json {
        json!({ "collection": self.collection, "id": self.id, "record": self.record })
    }

    pub fn from_json(json: &Json) -> Result<Change> {
        let text = |name: &str| {
            json[name]
                .as_str()
                .ok_or_else(|| Error::Invalid(format!("a change needs a string `{name}`")))
        };
        Ok(Change {
            collection: text("collection")?.into(),
            id: text("id")?.into(),
            // Not read here: a merge checks its spelling, as it does every record from another store.
            record: text("record")?.into(),
        })
    }

    fn key(&self) -> Result<String> {
        records::record_key(&self.collection, &self.id)
    }

    /// How many bytes `to_json` takes as text.
    fn json_len(&self) -> usize {
        r#"{"collection":,"id":,"record":}"#.len()
            + string_json_len(&self.collection)
            + string_json_len(&self.id)
            + string_json_len(&self.record)
    }
}

impl SyncRequest {
    /// `{ root, nodes, keys, have, changes, after }`, leaving out each part that is empty. The root
    /// is 32 hex characters, `nodes` is one string of 32 hex characters a hash, and `have` is an
    /// array of `[key, outline]`.
    pub fn to_json(&self) -> Json {
        let mut json = json!({});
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

    pub fn from_json(json: &Json) -> Result<SyncRequest> {
        const OF: &str = "a sync request";
        if !json.is_object() {
            return invalid("a sync request must be an object");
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
    /// `{ root, nodes, changes, want, after, gone }`, leaving out each part that is empty but the root,
    /// which is `null` when the copy holds no records. So no other JSON, such as the body of a
    /// server's error, reads as the answer of a copy with no records. `want` is an array of
    /// `[key, [field names]]`.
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
    /// Starts a sync with another copy. Send `session.request()` to the other copy, and finish with
    /// its answer.
    pub fn ask_sync(&mut self) -> Result<SyncSession> {
        self.ask_sync_within(SYNC_BUDGET_BYTES)
    }

    /// `ask_sync`, with requests of at most `budget_bytes`, for tests. The answering copy must be
    /// asked with `answer_sync_within` and the same budget.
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

    /// Answers a request on the copy asked: merges in the records it brings, then answers with
    /// what it asks for, as much as fits in 512 KB. It is all this copy does for a sync, and it
    /// keeps nothing about who asked.
    pub fn answer_sync(&mut self, request: &SyncRequest) -> Result<SyncReply> {
        self.answer_sync_within(request, SYNC_BUDGET_BYTES)
    }

    /// `answer_sync`, with an answer of at most `budget_bytes`, for tests.
    #[doc(hidden)]
    pub fn answer_sync_within(&mut self, request: &SyncRequest, budget_bytes: usize) -> Result<SyncReply> {
        check_budget(budget_bytes)?;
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
            // A record this copy does not hold after all is one it wants every field of.
            let ours = self.change_at(key)?;
            let ours = ours.as_ref().map_or(records::LIVE, |ours| &ours.record);
            let trade = records::trade(ours, theirs)?;
            let change = trade.send.map(|record| Change {
                collection: collection.into(),
                id: id.into(),
                record,
            });
            // Both or neither: an asking copy that sent its fields and got none back would end
            // the sync with the copies still apart.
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

    /// This copy's records after the tree key `after`, or from the first if `None`, in key order:
    /// as many as `room` has left, and whether that reached the last of them.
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

    /// Takes the answer to `session.request()` on the asking copy: merges in the records it brought,
    /// and returns the records that changed here and what is left to do.
    pub fn finish_sync(&mut self, session: &mut SyncSession, reply: &SyncReply) -> Result<(Vec<Changed>, SyncStep)> {
        if matches!(session.phase, Phase::Over) {
            return invalid("this sync is over: start another with ask_sync");
        }
        let changed = self.merge(&reply.changes)?;
        // Over, unless the answer leaves more to ask.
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
                // Before the records: a record that each copy wins some fields of is wanted and
                // brought as well.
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

    /// The next page of this copy's records, those after `after`, for a copy that had none.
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

    /// Takes in the summaries `reply` brought of the nodes `asked` for, and asks for the next nodes
    /// of the other copy's tree that this copy does not hold. Once it has them all, works out the
    /// records that differ.
    fn compare(
        &mut self,
        budget_bytes: usize,
        root: Hash,
        mut fetched: HashMap<Hash, Rc<Node>>,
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
            fetched.insert(hash, Rc::new(node));
            fetched_bytes += summary.len() + 3;
        }

        // Read afresh at each step, as this copy may have been written to since the last.
        let local = self.node_pointers()?;
        let mut missing = mst::missing(root, &local, &fetched)?;
        if !missing.is_empty() {
            // Only as many as an answer is likely to hold, judging by the summaries so far: the
            // rest would be asked for again next time anyway.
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

    /// Asks for the records left to fetch, asks which fields each copy wins of those both have,
    /// and sends those left to send, as many as fit.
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
        // Records first, up to half the budget, then keys, then records again in what is left: so
        // that neither waits for the other to finish.
        self.take_sends(&mut send, &mut room, &mut request.changes, budget_bytes / 2)?;
        for key in &fetch {
            if !room.take(string_json_len(key)) {
                break;
            }
            request.keys.push(key.clone());
        }
        let mut lost = Vec::new();
        for key in &have {
            // A record this copy no longer holds was lost to a crash: it is fetched like any other.
            let Some(ours) = self.change_at(key)? else {
                lost.push(key.clone());
                continue;
            };
            let outline = records::outline(&ours.record)?;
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
            // A record this copy no longer holds was lost to a crash: the next sync settles it.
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

    /// Syncs with the copy `exchange` reaches, which takes a request there and brings back that
    /// copy's `answer_sync`. Returns the records the answers changed here, and whether the two
    /// copies ended with the same records.
    ///
    /// They do, but for a write to either copy while they sync, such as from another device
    /// syncing with the same server. Those records go with the next sync.
    pub fn sync_with(&mut self, exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>) -> Result<Synced> {
        self.sync_within(SYNC_BUDGET_BYTES, exchange)
    }

    /// `sync_with`, with requests of at most `budget_bytes`, for tests. `exchange` must answer with
    /// `answer_sync_within` and the same budget.
    #[doc(hidden)]
    pub fn sync_within(&mut self, budget_bytes: usize, mut exchange: impl FnMut(&SyncRequest) -> Result<SyncReply>) -> Result<Synced> {
        let mut all = BTreeSet::new();
        let mut same = false;
        for _ in 0..ROUNDS {
            let mut session = self.ask_sync_within(budget_bytes)?;
            let step = loop {
                let reply = exchange(session.request())?;
                let (changed, step) = self.finish_sync(&mut session, &reply)?;
                all.extend(changed);
                if step != SyncStep::Send {
                    break step;
                }
            };
            same = step == SyncStep::Same;
            if same {
                break;
            }
        }
        Ok(Synced {
            changed: all.into_iter().collect(),
            same,
        })
    }
}
