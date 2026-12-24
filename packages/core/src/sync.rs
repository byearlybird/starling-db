// The sync protocol. README.md ("Syncing through a server") gives the overview. The answering copy
// keeps nothing between requests.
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
// Records have an order: by collection, then by ID. The asking copy names a range of them and the
// fingerprint of what it holds there (`Sum::fingerprint`). It starts with the range of everything.
// The answering copy says one of these:
// - It holds the same there.
// - It holds many records there. It cuts the range in parts, and gives its own fingerprint of each.
//   The asking copy goes on with the parts that differ.
// - It holds few records there. It lists each one's outline, which is the stamp of each field, and
//   the start of its hash. A stamp is all that a merge compares, unless two copies wrote under one
//   device name. So the asking copy knows which fields each copy lacks. It asks for some, and sends
//   others. A field travels one way, and a field that is the same on both copies does not travel.
// - The asking copy holds nothing there. So it sends its records there, whole.
//
// This is range-based set reconciliation: https://arxiv.org/abs/2212.13567. The parts are where the
// answering copy's file starts a new page, but the asking copy needs to know nothing of that. The
// two copies' trees need not have the same shape.
//
// Once nothing is left to ask or send, both copies hold the same, unless one was written to in the
// meantime. Then the sync compares everything again, up to `ROUNDS` times.
use std::collections::HashMap;

use serde_json::{Value as Json, json};

use crate::db::{Change, Changed, Db, each_record, read_record};
use crate::hash::{Hash, hex, parse_hex, record_hash};
use crate::{Error, Result, keys, records};

/// How many times a sync compares everything, before it leaves the rest to the next sync.
const ROUNDS: usize = 4;

/// The version of the sync messages that this copy writes and reads. A request says its version in
/// `v`.
pub const SYNC_VERSION: u64 = 2;

/// The most bytes of JSON that any one request or answer of a sync takes. A record too large to
/// fit travels alone, in a message as large as the record.
pub const SYNC_BUDGET_BYTES: usize = 512 * 1024;

/// The smallest budget that the tests may sync within, to make a sync take many steps.
#[doc(hidden)]
pub const MIN_SYNC_BUDGET_BYTES: usize = 32 * 1024;

/// Room for what a request or answer takes besides its records, ranges and wants, and for where a
/// list stops. A name with many control characters takes six bytes for each.
const ENVELOPE_BYTES: usize = 4096;

/// A range of up to this many records is answered with a list, not in parts.
const LISTED: u64 = 64;

/// The most ranges and records to ask for at once. What the answer has no room for is asked for
/// again.
const ASKED_RANGES: usize = 200;
const ASKED_RECORDS: usize = 2000;

/// A range of records, and the fingerprint of those that the asking copy holds in it. Each end is a
/// cut between records, written as the start of `<collection>/<id>`. A record belongs to the
/// range if its name is not before `from` and is before `to`, collection first and then ID.
#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    /// Where the range starts. Everything is after `""`.
    pub from: String,
    /// Where the range ends, or `None` if it has no end.
    pub to: Option<String>,
    /// The fingerprint of the records there. `None` if there are none.
    pub root: Option<Hash>,
}

/// What the answering copy says of a range.
#[derive(Clone, Debug, PartialEq)]
pub enum RangeReply {
    /// It holds the same records there.
    Same,
    /// The range in parts.
    Parts {
        /// Where each part but the first starts.
        cuts: Vec<String>,
        /// The fingerprint of the answering copy's records in each part. There is one more than there
        /// are cuts.
        roots: Vec<Option<Hash>>,
    },
    /// The records it holds there, in order.
    Records {
        /// Each record's `<collection>/<id>`, its outline, and the start of its hash. Empty if the
        /// asking copy holds nothing there: the records themselves are then in the reply.
        listed: Vec<(String, String, String)>,
        /// Where the list stops, if the reply had no room for the rest.
        next: Option<String>,
    },
}

/// A record to fetch: its `<collection>/<id>`, and the names of the fields, or `None` for all. No
/// names ask for a deletion.
pub type Want = (String, Option<Vec<String>>);

/// What an asking copy sends. Each part is optional, and the answering copy handles each one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncRequest {
    /// Ranges to compare.
    pub ranges: Vec<Range>,
    /// Records the asking copy wants.
    pub want: Vec<Want>,
    /// Records the asking copy sends, for the answering copy to merge in first.
    pub changes: Vec<Change>,
}

/// What the answering copy sends back to the asking copy.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncReply {
    /// The answering copy's root as it answers, after it merges what the request brought. `None`
    /// if it holds no records.
    pub root: Option<Hash>,
    /// What it says of each range asked about, in the order asked, for as many as fit.
    pub ranges: Vec<RangeReply>,
    /// The records wanted, in the order asked, as many as fit. Then the records of each range where the
    /// asking copy holds nothing.
    pub changes: Vec<Change>,
}

/// What one `Db::sync_step` did.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncStep {
    /// The records that this answer changed here. A later step may change one of them again.
    pub changed: Vec<Changed>,
    /// `None` while there is more to do. Once the sync is over, whether the two copies ended with
    /// the same records. If not, one of them was written to again and again while they synced. The
    /// rest goes with the next sync.
    pub same: Option<bool>,
}

/// One sync on the asking copy, from `Db::start_sync` to the `Db::sync_step` that ends it. It holds
/// what is left to ask and to send. It holds nothing of its own file, so the asking copy may be
/// read and written between steps, and may even be closed and opened again.
pub struct Syncer {
    budget_bytes: usize,
    request: SyncRequest,
    /// What is left to do, each as a stack.
    ///
    /// Ranges to ask about, by their two ends.
    ranges: Vec<(String, Option<String>)>,
    want: Vec<Want>,
    /// Fields of records to send.
    send: Vec<Want>,
    /// Ranges of keys (keys.rs) to send whole, because the other copy holds nothing there.
    upload: Vec<(Vec<u8>, Vec<u8>)>,
    rounds: usize,
    over: bool,
}

impl Syncer {
    /// The request to send next.
    pub fn request(&self) -> &SyncRequest {
        &self.request
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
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
        self.full |= self.taken && size_bytes > self.left_bytes;
        if !self.full {
            self.left_bytes = self.left_bytes.saturating_sub(size_bytes);
            self.taken = true;
        }
        !self.full
    }
}

fn string_json_len(text: &str) -> usize {
    serde_json::to_string(text).expect("strings serialize").len()
}

fn range_ends(from: &str, to: Option<&str>) -> (Vec<u8>, Vec<u8>) {
    (keys::cut(from), to.map_or(keys::END.to_vec(), keys::cut))
}

fn key_of(name: &str) -> Result<Vec<u8>> {
    match records::parse_record_key(name) {
        Some((collection, id)) => keys::of_record(collection, id),
        None => invalid(format!("{name:?} is not the key of a record")),
    }
}

/// The start of a record's hash. It tells two versions of one record apart, which their outlines
/// do not if two copies wrote under one device name.
fn version(key: &[u8], text: &str) -> String {
    hex(&record_hash(key, text.as_bytes())[..8])
}

fn json_array<T>(json: &Json, name: &str, of: &str, shape: &str, read: impl Fn(&Json) -> Option<T>) -> Result<Vec<T>> {
    let items = match &json[name] {
        Json::Null => return Ok(Vec::new()),
        Json::Array(items) => items.iter().map(read).collect(),
        _ => None,
    };
    items.ok_or_else(|| Error::Invalid(format!("{of}'s `{name}` must be an array of {shape}")))
}

fn changes_from_json(json: &Json, of: &str) -> Result<Vec<Change>> {
    match &json["changes"] {
        Json::Null => Ok(Vec::new()),
        Json::Array(changes) => changes.iter().map(Change::from_json).collect(),
        _ => invalid(format!("{of}'s `changes` must be an array")),
    }
}

fn root_to_json(root: &Option<Hash>) -> Json {
    root.as_ref().map(|root| hex(root)).into()
}

/// A string or null. Gives `None` for anything else.
fn text_or_null(json: &Json) -> Option<Option<String>> {
    match json {
        Json::Null => Some(None),
        Json::String(text) => Some(Some(text.clone())),
        _ => None,
    }
}

fn root_or_null(json: &Json) -> Option<Option<Hash>> {
    match text_or_null(json)? {
        Some(text) => parse_hex(&text).map(Some),
        None => Some(None),
    }
}

fn strings(json: &Json) -> Option<Vec<String>> {
    json.as_array()?.iter().map(|item| item.as_str().map(String::from)).collect()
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

    fn name(&self) -> String {
        format!("{}/{}", self.collection, self.id)
    }

    fn json_len(&self) -> usize {
        r#"{"collection":,"id":,"record":}"#.len()
            + string_json_len(&self.collection)
            + string_json_len(&self.id)
            + string_json_len(&self.record)
    }
}

impl Range {
    fn to_json(&self) -> Json {
        json!([self.from, self.to, root_to_json(&self.root)])
    }

    fn from_json(json: &Json) -> Option<Range> {
        match json.as_array()?.as_slice() {
            [from, to, root] => Some(Range {
                from: from.as_str()?.into(),
                to: text_or_null(to)?,
                root: root_or_null(root)?,
            }),
            _ => None,
        }
    }
}

impl RangeReply {
    fn to_json(&self) -> Json {
        match self {
            RangeReply::Same => Json::Null,
            RangeReply::Parts { cuts, roots } => json!({ "cuts": cuts, "roots": roots.iter().map(root_to_json).collect::<Json>() }),
            RangeReply::Records { listed, next: None } => json!({ "records": listed }),
            RangeReply::Records { listed, next } => json!({ "records": listed, "next": next }),
        }
    }

    fn from_json(json: &Json) -> Option<RangeReply> {
        if json.is_null() {
            return Some(RangeReply::Same);
        }
        if json["cuts"].is_null() {
            let listed = |item: &Json| match strings(item)?.try_into() {
                Ok::<[String; 3], _>([name, outline, version]) => Some((name, outline, version)),
                Err(_) => None,
            };
            return Some(RangeReply::Records {
                listed: json["records"].as_array()?.iter().map(listed).collect::<Option<_>>()?,
                next: text_or_null(&json["next"])?,
            });
        }
        let cuts = strings(&json["cuts"])?;
        let roots = json["roots"].as_array()?.iter().map(root_or_null).collect::<Option<Vec<_>>>()?;
        (roots.len() == cuts.len() + 1).then_some(RangeReply::Parts { cuts, roots })
    }
}

fn want_to_json((name, fields): &Want) -> Json {
    match fields {
        Some(fields) => json!([name, fields]),
        None => json!([name]),
    }
}

fn want_from_json(json: &Json) -> Option<Want> {
    match json.as_array()?.as_slice() {
        [name] => Some((name.as_str()?.into(), None)),
        [name, fields] => Some((name.as_str()?.into(), Some(strings(fields)?))),
        _ => None,
    }
}

impl SyncRequest {
    /// `{ v, ranges, want, changes }`, leaving out each part but `v` that is empty. `v` is
    /// `SYNC_VERSION`. A range is `[from, to, root]`, and a want is `[name]` or `[name, fields]`.
    pub fn to_json(&self) -> Json {
        let mut json = json!({ "v": SYNC_VERSION });
        if !self.ranges.is_empty() {
            json["ranges"] = self.ranges.iter().map(Range::to_json).collect();
        }
        if !self.want.is_empty() {
            json["want"] = self.want.iter().map(want_to_json).collect();
        }
        if !self.changes.is_empty() {
            json["changes"] = self.changes.iter().map(Change::to_json).collect();
        }
        json
    }

    /// Reads a request from its JSON. Fails with `Error::Version` for a request of another version
    /// than `SYNC_VERSION`, and with `Error::Invalid` for anything else that is not a request.
    pub fn from_json(json: &Json) -> Result<SyncRequest> {
        const OF: &str = "a sync request";
        if !json.is_object() {
            return invalid("a sync request must be an object");
        }
        match json["v"].as_u64() {
            Some(SYNC_VERSION) => {}
            Some(version) if version > 0 => {
                let behind = if version > SYNC_VERSION { "answers" } else { "asks" };
                return Err(Error::Version(format!(
                    "this sync request is version {version}, and this copy reads version {SYNC_VERSION}: update the copy that {behind}"
                )));
            }
            _ => return invalid("a sync request's `v` must be a whole number, 1 or more"),
        }
        Ok(SyncRequest {
            ranges: json_array(json, "ranges", OF, "[from, to, root]", Range::from_json)?,
            want: json_array(json, "want", OF, "[name, [field names]]", want_from_json)?,
            changes: changes_from_json(json, OF)?,
        })
    }

    /// Fails with `Error::Invalid` if a record that the request brings is not one. This is checked
    /// before anything is merged, so the copy that answers can tell a bad request, which is the
    /// asking copy's fault, from damage in its own file, which fails with `Error::Damaged`.
    fn check_changes(&self) -> Result<()> {
        self.changes.iter().try_for_each(|change| {
            records::check(&change.record).map_err(|problem| match problem {
                Error::Damaged(problem) => Error::Invalid(format!("a sync request brought {} as {problem}", change.name())),
                other => other,
            })
        })
    }
}

impl SyncReply {
    /// `{ root, ranges, changes }`, leaving out each part that is empty except the root. The root is
    /// `null` when the copy holds no records. So no other JSON, such as the body of a server's error,
    /// reads as the answer of a copy with no records. What is said of a range is `null` for the
    /// same, `{ cuts, roots }` or `{ records, next }`.
    pub fn to_json(&self) -> Json {
        let mut json = json!({ "root": root_to_json(&self.root) });
        if !self.ranges.is_empty() {
            json["ranges"] = self.ranges.iter().map(RangeReply::to_json).collect();
        }
        if !self.changes.is_empty() {
            json["changes"] = self.changes.iter().map(Change::to_json).collect();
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
        let Some(root) = json.get("root") else {
            return invalid("a sync reply needs a `root`: null from a copy with no records");
        };
        Ok(SyncReply {
            root: root_or_null(root).ok_or_else(|| Error::Invalid("a sync reply's `root` must be 32 hex characters".into()))?,
            ranges: json_array(
                json,
                "ranges",
                OF,
                "null, { cuts, roots } or { records, next }",
                RangeReply::from_json,
            )?,
            changes: changes_from_json(json, OF)?,
        })
    }
}

impl Db {
    fn range_root(&self, from: &str, to: Option<&str>) -> Result<Option<Hash>> {
        let (from, to) = range_ends(from, to);
        Ok(self.pages.sum(&from, &to)?.fingerprint())
    }

    /// The record of that name, or only the fields that are wanted. `None` if it is not here.
    fn change_of(&self, (name, fields): &Want) -> Result<Option<Change>> {
        let key = key_of(name)?;
        let Some(mut text) = read_record(&self.pages, &key)? else {
            return Ok(None);
        };
        if let Some(fields) = fields {
            text = records::select(&text, fields)?;
        }
        Change::new(&key, &text).map(Some)
    }

    /// Adds the records with `from <= key < to` to `changes`, as many as there is room for. Returns the
    /// key it stopped at, if that is before the end.
    fn take_records(&self, from: &[u8], to: &[u8], room: &mut Room, changes: &mut Vec<Change>) -> Result<Option<Vec<u8>>> {
        let mut stopped = None;
        each_record(&self.pages, from, to, &mut |key, text| {
            let change = Change::new(key, text)?;
            if !room.take(change.json_len()) {
                stopped = Some(key.to_vec());
                return Ok(false);
            }
            changes.push(change);
            Ok(true)
        })?;
        Ok(stopped)
    }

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
        let mut syncer = Syncer {
            budget_bytes,
            request: SyncRequest::default(),
            ranges: vec![(String::new(), None)],
            want: Vec::new(),
            send: Vec::new(),
            upload: Vec::new(),
            rounds: 1,
            over: false,
        };
        self.fill_request(&mut syncer)?;
        Ok(syncer)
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
        if self.root() == reply.root {
            return Ok(SyncStep { changed, same: Some(true) });
        }
        let asked = std::mem::take(&mut syncer.request);
        self.take_in(syncer, asked, reply)?;
        self.fill_request(syncer)?;
        if syncer.request == SyncRequest::default() {
            if syncer.rounds == ROUNDS {
                return Ok(SyncStep {
                    changed,
                    same: Some(false),
                });
            }
            syncer.rounds += 1;
            syncer.ranges.push((String::new(), None));
            self.fill_request(syncer)?;
        }
        syncer.over = false;
        Ok(SyncStep { changed, same: None })
    }

    /// Works out what `reply` leaves to do, once its records are merged in. It must bring some of what
    /// was asked for, or the sync would ask the same again without end.
    fn take_in(&self, syncer: &mut Syncer, asked: SyncRequest, reply: &SyncReply) -> Result<()> {
        let brought: HashMap<String, &Change> = reply.changes.iter().map(|change| (change.name(), change)).collect();
        let any_wanted = asked.want.iter().any(|(name, _)| brought.contains_key(name));
        if !asked.want.is_empty() && !any_wanted {
            return invalid("a sync reply brings none of the records asked for");
        }
        if asked.want.is_empty() && !asked.ranges.is_empty() && reply.ranges.is_empty() {
            return invalid("a sync reply answers none of the ranges asked about");
        }
        if reply.ranges.len() > asked.ranges.len() {
            return invalid("a sync reply answers more ranges than it was asked about");
        }
        for want in asked.want.into_iter().rev() {
            match brought.get(&want.0) {
                None => syncer.want.push(want),
                // What this copy asks for beats its own, unless two copies wrote under one device
                // name. Then its own may be the greater value, which the other copy lacks.
                Some(change) if want.1.is_some() && self.change_of(&want)?.as_ref() != Some(change) => syncer.send.push(want),
                Some(_) => {}
            }
        }
        // Last first, so that the top of each stack is the first in order.
        for (i, range) in asked.ranges.into_iter().enumerate().rev() {
            match reply.ranges.get(i) {
                Some(answer) => self.take_range(syncer, range, answer)?,
                None => syncer.ranges.push((range.from, range.to)),
            }
        }
        Ok(())
    }

    fn take_range(&self, syncer: &mut Syncer, range: Range, answer: &RangeReply) -> Result<()> {
        let (start, end) = range_ends(&range.from, range.to.as_deref());
        match answer {
            RangeReply::Same => {}
            RangeReply::Parts { cuts, roots } => {
                let mut edges = vec![(Some(range.from), start)];
                edges.extend(cuts.iter().map(|cut| (Some(cut.clone()), keys::cut(cut))));
                edges.push((range.to, end));
                if cuts.is_empty() || roots.len() != cuts.len() + 1 || !edges.is_sorted_by(|a, b| a.1 < b.1) {
                    return invalid("a sync reply does not cut a range into parts, in order");
                }
                for (part, root) in edges.windows(2).zip(roots).rev() {
                    let [(from, start), (to, end)] = part else {
                        unreachable!("windows of 2")
                    };
                    let ours = self.pages.sum(start, end)?.fingerprint();
                    if root.is_none() && ours.is_some() {
                        syncer.upload.push((start.clone(), end.clone()));
                    } else if *root != ours {
                        syncer.ranges.push((from.clone().unwrap_or_default(), to.clone()));
                    }
                }
            }
            RangeReply::Records { listed, next } => {
                let stop = next.as_deref().map_or(end.clone(), keys::cut);
                if stop > end || (next.is_some() && stop <= start) {
                    return invalid("a sync reply lists records outside the range it was asked about");
                }
                if next.is_some() {
                    syncer.ranges.push((next.clone().unwrap_or_default(), range.to));
                }
                if range.root.is_none() {
                    return Ok(()); // the records came whole, and are merged in
                }
                // What this copy holds between the records listed is what the other copy lacks.
                let mut from = start;
                let mut gaps = Vec::new();
                for (name, outline, their_version) in listed {
                    let key = key_of(name)?;
                    if key < from || key >= stop {
                        return invalid("a sync reply lists records in no order, or outside the range it was asked about");
                    }
                    gaps.push((from, key.clone()));
                    from = keys::after(&key);
                    let Some(ours) = read_record(&self.pages, &key)? else {
                        syncer.want.push((name.clone(), None));
                        continue;
                    };
                    if version(&key, &ours) == *their_version {
                        continue;
                    }
                    let trade = records::trade(&ours, outline).map_err(|problem| match problem {
                        Error::Damaged(problem) => Error::Invalid(format!("a sync reply lists {name} as {problem}")),
                        other => other,
                    })?;
                    syncer.want.extend(trade.want.map(|fields| (name.clone(), Some(fields))));
                    syncer.send.extend(trade.send.map(|fields| (name.clone(), Some(fields))));
                }
                gaps.push((from, stop));
                for (from, to) in gaps.into_iter().rev() {
                    if self.pages.sum(&from, &to)?.count > 0 {
                        syncer.upload.push((from, to));
                    }
                }
            }
        }
        Ok(())
    }

    /// Builds the next request from what is left to do, as much as fits: records to send first, then
    /// records to ask for, then ranges to ask about.
    fn fill_request(&self, syncer: &mut Syncer) -> Result<()> {
        let mut room = Room::new(syncer.budget_bytes);
        let request = &mut syncer.request;
        while let Some(send) = syncer.send.last() {
            // A record this copy no longer holds was lost to a crash. The next comparison finds it.
            if let Some(change) = self.change_of(send)? {
                if !room.take(change.json_len()) {
                    break;
                }
                request.changes.push(change);
            }
            syncer.send.pop();
        }
        while !room.full
            && let Some((from, to)) = syncer.upload.pop()
        {
            if let Some(stopped) = self.take_records(&from, &to, &mut room, &mut request.changes)? {
                syncer.upload.push((stopped, to));
            }
        }
        while request.want.len() < ASKED_RECORDS
            && let Some(want) = syncer.want.pop_if(|want| room.take(want_to_json(want).to_string().len()))
        {
            request.want.push(want);
        }
        while request.ranges.len() < ASKED_RANGES
            && let Some((from, to)) = syncer.ranges.last()
        {
            let root = self.range_root(from, to.as_deref())?;
            let (from, to) = (from.clone(), to.clone());
            let range = Range { from, to, root };
            if !room.take(range.to_json().to_string().len()) {
                break;
            }
            request.ranges.push(range);
            syncer.ranges.pop();
        }
        Ok(())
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
        request.check_changes()?;
        self.merge(&request.changes)?;
        let mut room = Room::new(budget_bytes);
        let mut reply = SyncReply {
            root: self.root(),
            ranges: Vec::new(),
            changes: Vec::new(),
        };
        for want in &request.want {
            // A record this copy no longer holds was lost to a crash or a restored backup.
            let Some(change) = self.change_of(want)? else { continue };
            if !room.take(change.json_len()) {
                return Ok(reply);
            }
            reply.changes.push(change);
        }
        for range in &request.ranges {
            let Some(answer) = self.answer_range(range, &mut room, &mut reply.changes)? else {
                break;
            };
            reply.ranges.push(answer);
        }
        Ok(reply)
    }

    /// Gives `None` if there is no room for any of the answer.
    fn answer_range(&self, range: &Range, room: &mut Room, changes: &mut Vec<Change>) -> Result<Option<RangeReply>> {
        let (from, to) = range_ends(&range.from, range.to.as_deref());
        if from >= to {
            return invalid(format!("a sync request's range ends at {:?}, before it starts", range.to));
        }
        let sum = self.pages.sum(&from, &to)?;
        if sum.fingerprint() == range.root {
            return Ok(room.take("null".len()).then_some(RangeReply::Same));
        }
        // The start of a list. It does not keep a record too large for any message from being the first
        // thing in this one.
        let taken = room.taken;
        if !room.take(r#"{"records":[],"next":}"#.len()) {
            return Ok(None);
        }
        room.taken = taken;
        let next_of = |stopped: Option<Vec<u8>>| stopped.map(|key| keys::cut_text(&key));
        if range.root.is_none() {
            let before = changes.len();
            let next = next_of(self.take_records(&from, &to, room, changes)?);
            return Ok((changes.len() > before).then_some(RangeReply::Records { listed: Vec::new(), next }));
        }
        if sum.count > LISTED {
            // As text, a cut may be a little before the key it is made from, and so not after the last one.
            let (mut cuts, mut last) = (Vec::new(), from.clone());
            for cut in self.pages.cuts(&from, &to)?.iter().map(|key| keys::cut_text(key)) {
                let key = keys::cut(&cut);
                if key > last {
                    cuts.push(cut);
                    last = key;
                }
            }
            if !cuts.is_empty() {
                let starts = std::iter::once(&range.from).chain(&cuts);
                let ends = cuts.iter().map(Some).chain([range.to.as_ref()]);
                let roots = starts.zip(ends).map(|(from, to)| self.range_root(from, to.map(String::as_str)));
                let parts = RangeReply::Parts {
                    roots: roots.collect::<Result<_>>()?,
                    cuts,
                };
                return Ok(room.take(parts.to_json().to_string().len()).then_some(parts));
            }
        }
        let (mut listed, mut stopped) = (Vec::new(), None);
        each_record(&self.pages, &from, &to, &mut |key, text| {
            let (collection, id) = keys::names(key)?;
            let item = (format!("{collection}/{id}"), records::outline(text)?, version(key, text));
            if !room.take(json!(item).to_string().len()) {
                stopped = Some(key.to_vec());
                return Ok(false);
            }
            listed.push(item);
            Ok(true)
        })?;
        Ok((stopped.is_none() || !listed.is_empty()).then_some(RangeReply::Records {
            listed,
            next: next_of(stopped),
        }))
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
