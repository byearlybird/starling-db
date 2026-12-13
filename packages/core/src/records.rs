// Each field of a live record holds the stamp of the write that last set it. The encoding is one
// stamp on the first line, then one line per field in name order:
//
//   7.phone
//   done false
//   list @3.laptop "errands"
//   title "Buy milk"
//
// A stamp is `<counter>.<device>`. The first line is the stamp that most fields hold. When several
// stamps are equally common, it is the highest of them. A field that holds the first-line stamp has
// the line `<name> <JSON>`. A field that holds another stamp has the line `<name> @<stamp> <JSON>`.
// So a record made in one write spells its stamp once. A live record with no fields is the single line `live`, and
// a deleted record is the single line `deleted`.
//
// Each record has exactly one encoding, so two stores holding the same records hold the same
// bytes and have the same root hash.
//
// A merge picks each field from one of the two records and never reads a value. So apart from
// `decode`, `encode` and the reads of values, this module handles each field as the text it came in.
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

use serde_json::{Value as Json, json};

use crate::{Error, Result};

/// A record's fields: each field name with its JSON value.
pub type Values = serde_json::Map<String, Json>;

/// Field order matters. The derived `Ord` is the merge order: counter first, then device to settle ties.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    /// The count. A later write has a higher count.
    pub counter: u64,
    /// The device that wrote. It settles a tie between equal counts.
    pub device: String,
}

impl Stamp {
    /// Reads a stamp from `<counter>.<device>`, as `Display` writes it.
    pub fn parse(text: &str) -> Option<Stamp> {
        parse_stamp(text).map(stamp_from)
    }
}

impl std::fmt::Display for Stamp {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}", self.counter, self.device)
    }
}

/// One field of a record: its value and the stamp of the write that set it.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The stamp of the write that set the field.
    pub stamp: Stamp,
    /// The field's value.
    pub value: Json,
}

/// A record decoded from its text, for code that builds or inspects one. The store keeps only the text.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    /// The record is here, with these fields.
    Live(BTreeMap<String, Field>),
    /// The record was deleted. A deleted record stays deleted.
    Deleted,
}

const KEY_SEPARATOR: char = '/';

/// Builds a record's tree key, `<collection>/<id>`. This makes each collection one key range.
pub fn record_key(collection: &str, id: &str) -> Result<String> {
    check_name(collection, "collection")?;
    check_name(id, "record id")?;
    Ok(format!("{collection}{KEY_SEPARATOR}{id}"))
}

/// Splits a stored key into its collection and ID. Gives `None` for a key that is not a record's.
pub fn parse_record_key(key: &str) -> Option<(&str, &str)> {
    let (collection, id) = key.split_once(KEY_SEPARATOR)?;
    let valid = !collection.is_empty() && !id.is_empty() && !id.contains(KEY_SEPARATOR);
    valid.then_some((collection, id))
}

fn check_name(name: &str, what: &str) -> Result<()> {
    if name.is_empty() || name.contains(KEY_SEPARATOR) {
        return Err(Error::Invalid(format!(
            "{what} {name:?} must be non-empty and must not contain \"{KEY_SEPARATOR}\""
        )));
    }
    Ok(())
}

/// Fails if serde_json was built with a feature that changes how it writes a value. Each record
/// must have one encoding, or two copies that hold the same records would have different root
/// hashes. Cargo turns a feature on for the whole program if any crate in it asks for it, so a
/// program can do this without knowing.
// The check is on the text serde_json writes, so it must write the text.
#[allow(clippy::cmp_owned)]
pub(crate) fn check_json_build() -> Result<()> {
    let sorted = serde_json::from_str::<Json>(r#"{"b":1,"a":2}"#).is_ok_and(|json| json.to_string() == r#"{"a":2,"b":1}"#);
    let plain_numbers = serde_json::from_str::<Json>("1.50").is_ok_and(|json| json.to_string() == "1.5");
    match (sorted, plain_numbers) {
        (true, true) => Ok(()),
        (false, _) => Err(Error::Invalid(
            "starlingdb cannot run with serde_json's \"preserve_order\" feature, which some crate in this program turns on".into(),
        )),
        (_, false) => Err(Error::Invalid(
            "starlingdb cannot run with serde_json's \"arbitrary_precision\" feature, which some crate in this program turns on".into(),
        )),
    }
}

/// Whitespace separates the parts of a field line, so field names and devices must not contain any.
pub fn check_token(token: &str, what: &str) -> Result<()> {
    if token.is_empty() || token.contains(char::is_whitespace) {
        return Err(Error::Invalid(format!("{what} {token:?} must be non-empty with no whitespace")));
    }
    Ok(())
}

fn damaged(text: &str, problem: &str) -> Error {
    Error::Damaged(format!("not a record ({problem}): {:?}", text.chars().take(60).collect::<String>()))
}

/// The text of a deleted record.
pub const DELETED: &str = "deleted";

/// A live record with no fields: what an insert or a merge starts from where there is no record.
pub const LIVE: &str = "live";

/// Says whether a record's text is that of a deleted record.
pub fn is_deleted(text: &str) -> bool {
    text == DELETED
}

/// A stamp as a record's text spells it: the counter, and the device borrowed from the text.
type StampRef<'a> = (u64, &'a str);

fn parse_stamp(stamp: &str) -> Option<StampRef<'_>> {
    let (counter, device) = stamp.split_once('.')?;
    Some((counter.parse().ok()?, device))
}

/// One field of a record's text, with its JSON not parsed. In an outline, every field's JSON is empty.
#[derive(Clone, Copy, PartialEq)]
struct Line<'a> {
    name: &'a str,
    stamp: StampRef<'a>,
    json: &'a str,
}

/// Splits the text after a field's name into the field's own stamp, if it has one, and its JSON.
fn split_stamp(rest: &str) -> (Option<&str>, &str) {
    match rest.strip_prefix('@') {
        Some(own) => {
            let (stamp, json) = own.split_once(' ').unwrap_or((own, ""));
            (Some(stamp), json)
        }
        None => (None, rest),
    }
}

/// Parses the fields of a live record's text, or of its outline.
fn lines(text: &str) -> Result<Vec<Line<'_>>> {
    let mut rows = text.split('\n');
    let head = rows.next().unwrap_or(text);
    let base = if head == LIVE {
        None
    } else {
        Some(parse_stamp(head).ok_or_else(|| damaged(text, "bad stamp"))?)
    };
    rows.map(|row| {
        let (name, rest) = row.split_once(' ').unwrap_or((row, ""));
        if name.is_empty() {
            return Err(damaged(text, "bad field line"));
        }
        let (own, json) = split_stamp(rest);
        let stamp = match own {
            Some(own) => parse_stamp(own),
            None => base,
        };
        let stamp = stamp.ok_or_else(|| damaged(text, "bad stamp"))?;
        Ok(Line { name, stamp, json })
    })
    .collect()
}

/// Picks the stamp for a record's first line: the one that most of its fields hold. When several
/// stamps are equally common, picks the highest. `None` for a record with no fields.
fn base_of<'a>(lines: &[Line<'a>]) -> Option<StampRef<'a>> {
    let first = lines.first()?.stamp;
    if lines.iter().all(|line| line.stamp == first) {
        return Some(first);
    }
    let mut stamps: Vec<StampRef> = lines.iter().map(|line| line.stamp).collect();
    stamps.sort_unstable();
    let (mut most, mut base, mut run) = (0, first, 0);
    for (index, stamp) in stamps.iter().enumerate() {
        run = if index > 0 && stamps[index - 1] == *stamp { run + 1 } else { 1 };
        // The loop meets runs lowest stamp first. So of two equally long runs, it keeps the higher.
        if run >= most {
            (most, base) = (run, *stamp);
        }
    }
    Some(base)
}

fn push_stamp(text: &mut String, (counter, device): StampRef) {
    write!(text, "{counter}.").expect("a string takes any text");
    text.push_str(device);
}

/// Builds the one text of a live record with these fields. The fields must be in name order.
fn text_of(lines: &[Line]) -> String {
    let Some(base) = base_of(lines) else {
        return LIVE.into();
    };
    let fields_bytes: usize = lines.iter().map(|line| line.name.len() + line.json.len() + 2).sum();
    let mut text = String::with_capacity(fields_bytes + 32);
    push_stamp(&mut text, base);
    for line in lines {
        text.push('\n');
        text.push_str(line.name);
        if line.stamp != base {
            text.push_str(" @");
            push_stamp(&mut text, line.stamp);
        }
        if !line.json.is_empty() {
            text.push(' ');
            text.push_str(line.json);
        }
    }
    text
}

/// Returns what `ours` becomes after `theirs` is merged in, or `None` if `ours` stays as it is. A
/// deletion wins. Otherwise each field takes the higher stamp. For equal stamps, it takes the greater
/// JSON text. So merging is commutative, associative and idempotent. `theirs` may hold only some of
/// the record's fields.
pub fn merge<'a>(ours: &str, theirs: &'a str) -> Result<Option<Cow<'a, str>>> {
    if is_deleted(ours) || ours == theirs {
        return Ok(None);
    }
    if is_deleted(theirs) {
        return Ok(Some(Cow::Borrowed(theirs)));
    }
    let (ours_lines, theirs_lines) = (lines(ours)?, lines(theirs)?);
    let mut merged = Vec::with_capacity(ours_lines.len().max(theirs_lines.len()));
    let (mut left, mut right) = (ours_lines.iter().peekable(), theirs_lines.iter().peekable());
    // Tracks whether any kept field differs from theirs as sent. If none does, their text is
    // already the result.
    let (mut kept_ours, mut took_theirs) = (false, false);
    loop {
        let order = match (left.peek(), right.peek()) {
            (None, None) => break,
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(a), Some(b)) => a.name.cmp(b.name),
        };
        let (a, b) = (left.next_if(|_| order.is_le()), right.next_if(|_| order.is_ge()));
        let theirs_wins = match (a, b) {
            (Some(a), Some(b)) => (b.stamp, b.json) > (a.stamp, a.json),
            (None, Some(_)) => true,
            _ => false,
        };
        if theirs_wins {
            took_theirs = true;
            merged.extend(b);
        } else {
            kept_ours |= a != b;
            merged.extend(a);
        }
    }
    if !took_theirs {
        return Ok(None);
    }
    if !kept_ours {
        return Ok(Some(Cow::Borrowed(theirs)));
    }
    Ok(Some(Cow::Owned(text_of(&merged))))
}

/// Returns the record's text without its values. Two copies need only the stamps to tell which
/// fields each should send the other.
pub fn outline(text: &str) -> Result<String> {
    if is_deleted(text) {
        return Ok(DELETED.into());
    }
    let bare: Vec<Line> = lines(text)?.into_iter().map(|line| Line { json: "", ..line }).collect();
    Ok(text_of(&bare))
}

/// Returns the part of a record that a copy asked for by naming fields. A deletion is returned
/// whole. Otherwise only the named fields are returned.
pub fn select(text: &str, names: &[String]) -> Result<String> {
    if is_deleted(text) {
        return Ok(DELETED.into());
    }
    let names: HashSet<&str> = names.iter().map(String::as_str).collect();
    let kept: Vec<Line> = lines(text)?.into_iter().filter(|line| names.contains(line.name)).collect();
    Ok(text_of(&kept))
}

/// What one copy of a record sends to, and wants from, a copy that holds another version of it.
#[derive(Debug, PartialEq)]
pub struct Trade {
    /// The fields where this copy's record wins, as a record of only those fields. Or the deletion,
    /// if this copy's record is deleted.
    pub send: Option<String>,
    /// The names of the fields where the other copy's record wins. An empty list asks for the
    /// deletion.
    pub want: Option<Vec<String>>,
}

/// Works out what two copies of a record must send each other, from our text and their outline.
pub fn trade(ours: &str, their_outline: &str) -> Result<Trade> {
    if is_deleted(their_outline) {
        // Want it even if ours is deleted too, so that every record asked about gets an answer.
        return Ok(Trade {
            send: None,
            want: Some(Vec::new()),
        });
    }
    if is_deleted(ours) {
        return Ok(Trade {
            send: Some(DELETED.into()),
            want: None,
        });
    }
    let (ours_lines, theirs_lines) = (lines(ours)?, lines(their_outline)?);
    let (mut send, mut want) = (Vec::new(), Vec::new());
    let (mut left, mut right) = (ours_lines.iter().peekable(), theirs_lines.iter().peekable());
    loop {
        let order = match (left.peek(), right.peek()) {
            (None, None) => break,
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(a), Some(b)) => a.name.cmp(b.name),
        };
        match (left.next_if(|_| order.is_le()), right.next_if(|_| order.is_ge())) {
            (Some(a), Some(b)) if a.stamp > b.stamp => send.push(*a),
            (Some(a), Some(b)) if a.stamp < b.stamp => want.push(b.name.to_owned()),
            (Some(a), None) => send.push(*a),
            (None, Some(b)) => want.push(b.name.to_owned()),
            _ => {}
        }
    }
    if send.is_empty() && want.is_empty() {
        // The stamps are the same, but this record came up because the two versions differ. So two
        // copies wrote under one device name. Both records travel whole, and the merges settle each
        // field by its value.
        return Ok(Trade {
            send: Some(ours.into()),
            want: Some(theirs_lines.iter().map(|line| line.name.to_owned()).collect()),
        });
    }
    Ok(Trade {
        send: (!send.is_empty()).then(|| text_of(&send)),
        want: (!want.is_empty()).then_some(want),
    })
}

/// Returns the record with the fields of `patch` set on it, each stamped as one write by `device`.
/// The new stamp is above every stamp in the record, so the write wins over all that this store has
/// seen of the record. The other fields keep their stamps and their text. `text` is `LIVE` for a
/// new record.
pub fn patched(text: &str, patch: &Values, device: &str) -> Result<String> {
    if text == LIVE && !patch.is_empty() {
        return Ok(written(patch, device));
    }
    let old = lines(text)?;
    // Refuse at the last counter. A counter that wrapped around would lose to every earlier write.
    let counter = old
        .iter()
        .map(|line| line.stamp.0)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| Error::Invalid("the record holds the last counter there is, so it can't be updated".into()))?;
    // Each value has one text, because serde_json keeps object keys sorted and prints each number
    // one way.
    let mut jsons = Vec::with_capacity(256);
    let mut ends = Vec::with_capacity(patch.len());
    for value in patch.values() {
        serde_json::to_writer(&mut jsons, value).expect("JSON values serialize");
        ends.push(jsons.len());
    }
    let jsons = std::str::from_utf8(&jsons).expect("serde_json writes UTF-8");
    let mut start = 0;
    let mut set = patch.keys().zip(ends).map(|(name, end)| {
        let line = Line {
            name,
            stamp: (counter, device),
            json: &jsons[start..end],
        };
        start = end;
        line
    });

    let mut merged = Vec::with_capacity(old.len() + patch.len());
    let mut kept = old.into_iter().peekable();
    let mut next = set.next();
    while let Some(line) = next {
        while let Some(before) = kept.next_if(|old| old.name < line.name) {
            merged.push(before);
        }
        kept.next_if(|old| old.name == line.name);
        merged.push(line);
        next = set.next();
    }
    merged.extend(kept);
    Ok(text_of(&merged))
}

/// Builds a new record of `values`, all stamped as `device`'s first write. The result is what
/// `patched` makes of them. It skips the steps an insert does not need, because inserts are most of
/// a first load.
fn written(values: &Values, device: &str) -> String {
    let mut text = Vec::with_capacity(256);
    text.extend_from_slice(b"1.");
    text.extend_from_slice(device.as_bytes());
    for (name, value) in values {
        text.push(b'\n');
        text.extend_from_slice(name.as_bytes());
        text.push(b' ');
        serde_json::to_writer(&mut text, value).expect("JSON values serialize");
    }
    String::from_utf8(text).expect("serde_json writes UTF-8")
}

/// Writes a record as text.
pub fn encode(record: &Record) -> String {
    let Record::Live(fields) = record else {
        return DELETED.into();
    };
    let jsons: Vec<String> = fields.values().map(|field| field.value.to_string()).collect();
    let lines: Vec<Line> = fields
        .iter()
        .zip(&jsons)
        .map(|((name, field), json)| Line {
            name,
            stamp: (field.stamp.counter, &field.stamp.device),
            json,
        })
        .collect();
    text_of(&lines)
}

/// Returns a field's JSON, given the text after its name on its line.
fn json_of(rest: &str) -> &str {
    split_stamp(rest).1
}

/// Reads the values of a live record this store holds, and leaves the stamps unread. Everything a
/// store holds was written here or passed `check`. Its slot is also checked against its checksum.
/// So the spelling of the text is not checked again.
pub fn stored_values(text: &str) -> Result<Values> {
    let mut values = Values::new();
    for field in stored_fields(text) {
        let (name, json) = field?;
        values.insert(name.to_owned(), serde_json::from_str(json).map_err(|_| damaged(text, "bad JSON"))?);
    }
    Ok(values)
}

/// The name and JSON of each field of a record this store holds.
fn stored_fields(text: &str) -> impl Iterator<Item = Result<(&str, &str)>> {
    text.split('\n').skip(1).map(move |row| {
        let (name, rest) = row.split_once(' ').ok_or_else(|| damaged(text, "bad field line"))?;
        Ok((name, json_of(rest)))
    })
}

/// Writes the values of a live record this store holds as a JSON object, `{"<name>":<value>,…}`,
/// in name order, as `stored_values` reads them. Each value's JSON is copied as it is stored, and
/// none is parsed: it trusts the stored JSON, as `stored_values` does.
pub fn write_values_json(text: &str, out: &mut Vec<u8>) -> Result<()> {
    out.push(b'{');
    for (i, field) in stored_fields(text).enumerate() {
        let (name, json) = field?;
        if i > 0 {
            out.push(b',');
        }
        write_json_string(name, out);
        out.push(b':');
        out.extend_from_slice(json.as_bytes());
    }
    out.push(b'}');
    Ok(())
}

/// Writes `text` as a JSON string.
pub fn write_json_string(text: &str, out: &mut Vec<u8>) {
    serde_json::to_writer(out, text).expect("writing a string to memory cannot fail");
}

/// Returns the JSON text of one field of a record this store holds, and leaves the other fields
/// unread.
/// `None` if the record is deleted or has no such field.
pub fn stored_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split('\n')
        .skip(1)
        .find_map(|row| Some(json_of(row.strip_prefix(name)?.strip_prefix(' ')?)))
}

/// Reads the stamp of each field from a record's text.
pub fn stored_stamps(text: &str) -> Result<BTreeMap<String, Stamp>> {
    let stamps = lines(text)?.into_iter().map(|line| (line.name.to_owned(), stamp_from(line.stamp)));
    Ok(stamps.collect())
}

fn stamp_from((counter, device): StampRef) -> Stamp {
    Stamp {
        counter,
        device: device.into(),
    }
}

/// Refuses a record from another store unless its text is exactly what this store would write. It
/// also refuses a field name or device that this store would not write. A merge keeps each field as
/// the text it came in, so every read here must understand that text. A record with only some of its
/// fields passes, because a sync sends records that way.
pub fn check(text: &str) -> Result<()> {
    if is_deleted(text) {
        return Ok(());
    }
    let lines = lines(text)?;
    let mut canonical = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        check_token(line.name, "field name")?;
        check_token(line.stamp.1, "device")?;
        if index > 0 && lines[index - 1].name >= line.name {
            return Err(damaged(text, "fields out of order"));
        }
        let value: Json = serde_json::from_str(line.json).map_err(|_| damaged(text, "bad JSON"))?;
        canonical.clear();
        serde_json::to_writer(&mut canonical, &value).expect("JSON values serialize");
        if canonical != line.json.as_bytes() {
            return Err(damaged(text, "not in canonical form"));
        }
    }
    if text_of(&lines) != text {
        return Err(damaged(text, "not in canonical form"));
    }
    Ok(())
}

/// How one record differs between two versions of it.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordChange {
    /// Each version's state: `"live"`, `"deleted"`, or `"absent"` if there is no such version.
    pub before: &'static str,
    /// The record's text after the change.
    pub after: &'static str,
    /// Each field whose value differs, with its value before and after. A side is `None` where
    /// that version lacks the field. A deleted or absent version has no fields.
    pub fields: BTreeMap<String, (Option<Json>, Option<Json>)>,
}

impl RecordChange {
    /// `{ before, after, fields: { <name>: { before, after } } }`, leaving out a side that lacks
    /// the field.
    pub fn to_json(&self) -> Json {
        let fields = self.fields.iter().map(|(name, (before, after))| {
            let mut field = json!({});
            if let Some(before) = before {
                field["before"] = before.clone();
            }
            if let Some(after) = after {
                field["after"] = after.clone();
            }
            (name.clone(), field)
        });
        json!({ "before": self.before, "after": self.after, "fields": Json::Object(fields.collect()) })
    }
}

/// Compares two versions of a record, each in its text encoding, or `None` for a version that does
/// not exist. It compares values and not stamps. So `fields` is empty when only stamps differ.
pub fn compare(before: Option<&str>, after: Option<&str>) -> Result<RecordChange> {
    let read = |text: Option<&str>| -> Result<(&'static str, BTreeMap<String, Field>)> {
        Ok(match text.map(decode).transpose()? {
            None => ("absent", BTreeMap::new()),
            Some(Record::Deleted) => ("deleted", BTreeMap::new()),
            Some(Record::Live(fields)) => ("live", fields),
        })
    };
    let ((before, was), (after, mut is)) = (read(before)?, read(after)?);
    let mut fields = BTreeMap::new();
    for (name, from) in was {
        let to = is.remove(&name).map(|field| field.value);
        if to.as_ref() != Some(&from.value) {
            fields.insert(name, (Some(from.value), to));
        }
    }
    fields.extend(is.into_iter().map(|(name, to)| (name, (None, Some(to.value)))));
    Ok(RecordChange { before, after, fields })
}

/// Reads a record from its text, which is checked as `check` does.
pub fn decode(text: &str) -> Result<Record> {
    check(text)?;
    if is_deleted(text) {
        return Ok(Record::Deleted);
    }
    let mut fields = BTreeMap::new();
    for line in lines(text)? {
        let value = serde_json::from_str(line.json).map_err(|_| damaged(text, "bad JSON"))?;
        fields.insert(
            line.name.to_owned(),
            Field {
                stamp: stamp_from(line.stamp),
                value,
            },
        );
    }
    Ok(Record::Live(fields))
}
