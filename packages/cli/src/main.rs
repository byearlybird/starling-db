// help.rs documents what each command does. It is what `starlingdb help` prints.
mod help;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Read, Write};
use std::path::Path;

use serde_json::{Map, Value as Json, json};
use starlingdb::hash::hex;
use starlingdb::{Change, Changed, Db, Field, Query, Record, RecordDiff, State, records};

/// The device name for opening a file that the command never writes to. So this name never reaches
/// a stamp.
const READER: &str = "starling-cli";

enum Failure {
    Usage(String),
    Error(String),
}

impl From<starlingdb::Error> for Failure {
    fn from(error: starlingdb::Error) -> Self {
        Failure::Error(error.to_string())
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Failure::Error(error.to_string())
    }
}

type Result<T> = std::result::Result<T, Failure>;

fn error<T>(message: impl Into<String>) -> Result<T> {
    Err(Failure::Error(message.into()))
}

enum Output {
    Value(Json),
    Lines(Vec<Json>),
    Text(&'static str),
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&args) {
        Ok(output) => match print(output) {
            Ok(()) => 0,
            // The reader went away, as `head` does. Nothing is wrong with the command.
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => 0,
            Err(error) => {
                eprintln!("starlingdb: {error}");
                1
            }
        },
        Err(Failure::Error(message)) => {
            eprintln!("starlingdb: {message}");
            1
        }
        Err(Failure::Usage(message)) => {
            eprintln!("starlingdb: {message}\nRun `starlingdb help` to see the commands.");
            2
        }
    };
    std::process::exit(code);
}

fn print(output: Output) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    match output {
        Output::Text(text) => out.write_all(text.as_bytes())?,
        Output::Value(value) if out.is_terminal() => writeln!(out, "{value:#}")?,
        Output::Value(value) => writeln!(out, "{value}")?,
        Output::Lines(lines) => {
            for line in lines {
                writeln!(out, "{line}")?;
            }
        }
    }
    out.flush()
}

fn run(args: &[String]) -> Result<Output> {
    let (mut flags, mut words) = (Vec::new(), Vec::new());
    let mut args = args.iter().map(String::as_str);
    for arg in args.by_ref() {
        match arg {
            "--" => break,
            _ if arg.starts_with("--") => flags.push(arg),
            _ => words.push(arg),
        }
    }
    words.extend(args);
    let Some((&command, rest)) = words.split_first() else {
        return Ok(Output::Text(help::HELP));
    };
    if command == "help" || command == "-h" || flags.contains(&"--help") {
        return Ok(Output::Text(help::HELP));
    }
    let (mut dry_run, mut base) = (false, None);
    for flag in flags {
        match (command, flag.split_once('=')) {
            ("merge", None) if flag == "--dry-run" => dry_run = true,
            ("merge", Some(("--base", file))) if !file.is_empty() => base = Some(file),
            _ => return Err(Failure::Usage(format!("`starlingdb {command}` takes no {flag}"))),
        }
    }
    let usage = |shape: &str| Failure::Usage(format!("usage: starlingdb {command} {shape}"));
    let value = match (command, rest) {
        ("describe", [file]) => describe(file)?,
        ("get", [file, collection, id]) => get(file, collection, id)?,
        ("query", [file, collection]) => query(file, collection, None)?,
        ("query", [file, collection, options]) => query(file, collection, Some(options))?,
        ("write", [file]) => {
            if std::io::stdin().is_terminal() {
                return Err(usage("<file> <writes>, or the writes on stdin"));
            }
            let mut writes = String::new();
            std::io::stdin().read_to_string(&mut writes)?;
            write(file, &writes)?
        }
        ("write", [file, writes]) => write(file, writes)?,
        ("branch", [file, new_file]) => branch(file, new_file)?,
        ("changes", [file]) => changes(file)?,
        ("diff", [file, other]) => diff(file, other)?,
        ("merge", [file, other]) => merge(file, other, base, dry_run)?,
        ("verify", [file]) => verify(file)?,
        ("dump", [file]) => return Ok(Output::Lines(dump(file)?)),
        _ => {
            return Err(match shape(command) {
                Some(shape) => usage(shape),
                None => Failure::Usage(format!("there is no command `{command}`")),
            });
        }
    };
    Ok(Output::Value(value))
}

fn shape(command: &str) -> Option<&'static str> {
    Some(match command {
        "describe" | "changes" | "verify" | "dump" => "<file>",
        "get" => "<file> <collection> <id>",
        "query" => "<file> <collection> [<query>]",
        "write" => "<file> [<writes>]",
        "branch" => "<file> <new-file>",
        "diff" => "<file> <other-file>",
        "merge" => "<file> <other-file> [--dry-run] [--base=<file>]",
        _ => return None,
    })
}

/// Opens a file that must already exist. Opening a missing file would create it, and a mistyped
/// path would then read as an empty database.
fn open(path: &str) -> Result<Db> {
    if !Path::new(path).is_file() {
        return error(format!("there is no database file at {path}"));
    }
    Ok(Db::open(path, READER)?)
}

fn open_both(path: &str, other: &str) -> Result<(Db, Db)> {
    if let (Ok(a), Ok(b)) = (std::fs::canonicalize(path), std::fs::canonicalize(other))
        && a == b
    {
        return error(format!("{path} and {other} are the same file"));
    }
    Ok((open(path)?, open(other)?))
}

fn parse_json(text: &str, what: &str) -> Result<Json> {
    serde_json::from_str(text).map_err(|problem| Failure::Error(format!("{what} must be JSON: {problem}")))
}

fn root(db: &Db) -> Json {
    db.root().map_or(Json::Null, |root| hex(&root).into())
}

/// Makes a name that no other run has used. So however a file is copied, two different writes never
/// get the same stamp. `RandomState`'s keys come from the OS's random source. The time and PID are
/// mixed in too.
fn new_device() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    hasher.write_u128(since.as_nanos());
    hasher.write_u32(std::process::id());
    format!("cli-{:016x}", hasher.finish())
}

fn describe(path: &str) -> Result<Json> {
    const SAMPLES: usize = 3;
    let mut db = open(path)?;
    let mut tx = db.begin();
    let mut collections = Vec::new();
    for name in tx.collections()? {
        let found = tx.query(&name, &Query::default())?;
        // For each field, this counts the records that hold it and collects the types of value it
        // holds.
        let mut fields: BTreeMap<&str, (usize, BTreeSet<&str>)> = BTreeMap::new();
        for record in &found {
            for (field, value) in &record.values {
                let (count, types) = fields.entry(field).or_default();
                *count += 1;
                types.insert(type_name(value));
            }
        }
        let fields: Map<String, Json> = fields
            .into_iter()
            .map(|(field, (count, types))| (field.to_owned(), json!({ "records": count, "types": types })))
            .collect();
        let sample: Vec<Json> = found
            .iter()
            .take(SAMPLES)
            .map(|record| json!({ "id": record.id, "values": record.values }))
            .collect();
        collections.push(json!({
            "name": name,
            "records": found.len(),
            "deleted": tx.deleted_ids(&name, None)?.len(),
            "fields": fields,
            "sample": sample,
        }));
    }
    drop(tx);
    Ok(json!({
        "file": path,
        "sizeBytes": db.size_bytes()?,
        "root": root(&db),
        "collections": collections,
    }))
}

fn type_name(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "boolean",
        Json::Number(_) => "number",
        Json::String(_) => "string",
        Json::Array(_) => "array",
        Json::Object(_) => "object",
    }
}

fn get(path: &str, collection: &str, id: &str) -> Result<Json> {
    Ok(match open(path)?.begin().state(collection, id)? {
        State::Live(values) => json!({ "kind": "live", "values": values }),
        State::Deleted => json!({ "kind": "deleted" }),
        State::Absent => json!({ "kind": "absent" }),
    })
}

fn query(path: &str, collection: &str, options: Option<&str>) -> Result<Json> {
    let query = match options {
        Some(options) => Query::parse(&parse_json(options, "a query")?)?,
        None => Query::default(),
    };
    let found = open(path)?.begin().query(collection, &query)?;
    Ok(found
        .into_iter()
        .map(|record| json!({ "id": record.id, "values": record.values }))
        .collect())
}

fn write(path: &str, writes: &str) -> Result<Json> {
    let writes = match parse_json(writes, "the writes")? {
        Json::Array(writes) => writes,
        one @ Json::Object(_) => vec![one],
        _ => return error("the writes must be a JSON array of writes, or one write"),
    };
    let created = !Path::new(path).exists();
    let device = new_device();
    let mut db = Db::open(path, &device)?;
    let mut tx = db.begin();
    for write in &writes {
        tx.apply(write)?;
    }
    tx.commit()?;
    let root = root(&db);
    db.close()?;
    Ok(json!({ "written": writes.len(), "root": root, "device": device, "created": created }))
}

fn branch(path: &str, new_path: &str) -> Result<Json> {
    // The file is held open while it is read, so no commit lands halfway through the copy.
    let db = open(path)?;
    let mut copy = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(new_path)
        .map_err(|problem| {
            Failure::Error(match problem.kind() {
                std::io::ErrorKind::AlreadyExists => format!("{new_path} is already there. A branch must be a new file."),
                _ => format!("{new_path}: {problem}"),
            })
        })?;
    let bytes = db.to_bytes()?;
    copy.write_all(&bytes)?;
    copy.sync_all()?;
    drop(copy);
    std::fs::write(base_path(new_path), &bytes)?;
    let from = std::fs::canonicalize(path)?;
    std::fs::write(origin_path(new_path), from.to_string_lossy().as_bytes())?;
    let root = root(&db);
    Ok(json!({ "branch": new_path, "from": path, "root": root }))
}

fn base_path(path: &str) -> String {
    format!("{path}.base")
}

fn origin_path(path: &str) -> String {
    format!("{path}.base.from")
}

fn branched_from(path: &str, from: &str) -> bool {
    let (Ok(origin), Ok(from)) = (std::fs::read_to_string(origin_path(path)), std::fs::canonicalize(from)) else {
        return false;
    };
    Path::new(&origin) == from
}

fn changes(path: &str) -> Result<Json> {
    let mut db = open(path)?;
    let base = base_path(path);
    // For a file that is not a branch, every record counts as a change, as if the file were
    // branched from an empty file.
    let (mut start, since) = match read_db(&base)? {
        Some(start) => (start, "the branch was made or last merged"),
        None => (Db::in_memory(READER)?, "the file was empty"),
    };
    let changed: Vec<Json> = start.diff(&mut db)?.iter().map(difference).collect();
    Ok(json!({ "since": since, "changed": changed }))
}

fn diff(path: &str, other: &str) -> Result<Json> {
    let (mut db, mut other) = open_both(path, other)?;
    let differences: Vec<Json> = db.diff(&mut other)?.iter().map(difference).collect();
    Ok(json!({ "sameRecords": differences.is_empty(), "differences": differences }))
}

fn merge(path: &str, other_path: &str, given_base: Option<&str>, dry_run: bool) -> Result<Json> {
    let (mut db, mut other) = open_both(path, other_path)?;
    let differences = db.diff(&mut other)?;
    // A dry run merges into a copy of this file held in memory. So it runs the real merge, and
    // shows only the records the merge would change.
    let mut copy;
    let merged = if dry_run {
        copy = Db::from_bytes(db.to_bytes()?, READER)?;
        &mut copy
    } else {
        &mut db
    };
    let merged_records = merged.merge_from(&mut other)?;
    let before: BTreeMap<(&str, &str), &Option<Record>> = differences
        .iter()
        .map(|diff| ((diff.collection.as_str(), diff.id.as_str()), &diff.before))
        .collect();
    let mut changed = Vec::new();
    for Changed { collection, id } in merged_records {
        let after = record(merged, &collection, &id)?;
        let before = before.get(&(collection.as_str(), id.as_str())).copied().cloned().flatten();
        changed.push(difference(&RecordDiff {
            collection,
            id,
            before,
            after,
        }));
    }
    let (base, conflicts) = match merge_base(path, other_path, given_base)? {
        Some((base_path, mut base)) => (base_path.into(), conflicts(&differences, &mut base, merged)?.into()),
        None => (Json::Null, Json::Null),
    };
    let mut report = json!({ "changed": changed, "base": base, "conflicts": conflicts });
    if dry_run {
        report["dryRun"] = true.into();
        return Ok(report);
    }
    report["root"] = root(&db);
    // This is false when this file holds records that the other lacks. To make the two the same,
    // merge the other way.
    report["sameRecords"] = (db.root() == other.root()).into();
    db.close()?;
    // After the merge, this file holds all of the other. So the other file is where the two last
    // agreed. Moving the branch's `.base` there stops the next merge and `changes` from reporting
    // what this merge settled. Do this only between a branch and its origin. With any other file,
    // the two may not agree there.
    let branch = if given_base.is_some() {
        None
    } else if branched_from(other_path, path) {
        Some(other_path)
    } else if branched_from(path, other_path) {
        Some(path)
    } else {
        None
    };
    if let Some(branch) = branch {
        drop(other);
        replace_file(&base_path(branch), other_path)?;
    }
    report["baseMoved"] = branch.is_some().into();
    Ok(report)
}

/// Copies `from` to a file beside `path`, then renames it over `path`. So a crash leaves the old
/// file or the new one, and never half of each.
fn replace_file(path: &str, from: &str) -> Result<()> {
    let temporary = format!("{path}.tmp");
    std::fs::copy(from, &temporary)?;
    std::fs::File::open(&temporary)?.sync_all()?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

fn merge_base(path: &str, other: &str, given: Option<&str>) -> Result<Option<(String, Db)>> {
    // Each base is read into memory and never opened, because opening a file can write to it. Also,
    // git's `%O` is an empty file when two branches added the same file.
    if let Some(given) = given {
        let Some(base) = read_db(given)? else {
            return error(format!("there is no database file at {given}"));
        };
        return Ok(Some((given.into(), base)));
    }
    for base in [base_path(other), base_path(path)] {
        if let Some(db) = read_db(&base)? {
            return Ok(Some((base, db)));
        }
    }
    Ok(None)
}

/// Reads the database a file holds into memory, and never opens it. `None` if there is no file.
fn read_db(path: &str) -> Result<Option<Db>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(Db::from_bytes(bytes, READER)?)),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(problem) => error(format!("{path}: {problem}")),
    }
}

/// Returns a record with its stamps, as `db` holds it. `None` if `db` never held the record.
fn record(db: &mut Db, collection: &str, id: &str) -> Result<Option<Record>> {
    Ok(db
        .change(collection, id)?
        .map(|change| records::decode(&change.record))
        .transpose()?)
}

/// Lists the edits the merge drops, as `starlingdb help` describes `conflicts`. A field that both
/// sides set to the same value is not a conflict.
fn conflicts(differences: &[RecordDiff], base: &mut Db, merged: &mut Db) -> Result<Vec<Json>> {
    let mut found = Vec::new();
    for RecordDiff {
        collection,
        id,
        before: ours,
        after: theirs,
    } in differences
    {
        let base = record(base, collection, id)?;
        let base_fields = match &base {
            Some(Record::Live(fields)) => Some(fields),
            // A record that was already deleted at the base is deleted on both sides. So there is
            // nothing to drop.
            Some(Record::Deleted) => continue,
            None => None,
        };
        let (our_edits, their_edits) = (edited(ours, base_fields), edited(theirs, base_fields));
        let (deleted_by, dropped) = match (ours, theirs) {
            (Some(Record::Deleted), Some(Record::Live(_))) => ("ours", &their_edits),
            (Some(Record::Live(_)), Some(Record::Deleted)) => ("theirs", &our_edits),
            (Some(Record::Live(_)), Some(Record::Live(_))) => {
                let Some(Record::Live(after)) = record(merged, collection, id)? else {
                    continue;
                };
                for (name, our_value) in &our_edits {
                    let Some(their_value) = their_edits.get(name) else { continue };
                    if our_value == their_value {
                        continue;
                    }
                    let kept = if after.get(*name).map(|field| &field.value) == Some(*our_value) {
                        "ours"
                    } else {
                        "theirs"
                    };
                    let mut conflict = json!({ "collection": collection, "id": id, "field": name, "ours": our_value, "theirs": their_value, "kept": kept });
                    if let Some(was) = base_fields.and_then(|base| base.get(*name)) {
                        conflict["base"] = was.value.clone();
                    }
                    found.push(conflict);
                }
                continue;
            }
            _ => continue,
        };
        if !dropped.is_empty() {
            found.push(json!({ "collection": collection, "id": id, "deletedBy": deleted_by, "dropped": dropped, "kept": deleted_by }));
        }
    }
    Ok(found)
}

/// Returns the fields that a side wrote since the base. These are the fields with a stamp that the
/// base does not hold.
fn edited<'a>(record: &'a Option<Record>, base: Option<&BTreeMap<String, Field>>) -> BTreeMap<&'a str, &'a Json> {
    let Some(Record::Live(fields)) = record else {
        return BTreeMap::new();
    };
    fields
        .iter()
        .filter(|(name, field)| base.and_then(|base| base.get(*name)).map(|was| &was.stamp) != Some(&field.stamp))
        .map(|(name, field)| (name.as_str(), &field.value))
        .collect()
}

fn verify(path: &str) -> Result<Json> {
    let db = open(path)?;
    db.verify()?;
    Ok(json!({ "ok": true, "root": root(&db), "sizeBytes": db.size_bytes()? }))
}

fn dump(path: &str) -> Result<Vec<Json>> {
    // Keys run by collection, then ID. But `a.b/x` sorts before `a/x`, so put the collections in
    // order.
    let mut by_collection: BTreeMap<String, Vec<Json>> = BTreeMap::new();
    for Change { collection, id, record } in open(path)?.changes()? {
        let line = match records::decode(&record)? {
            Record::Live(fields) => {
                let values: Map<String, Json> = fields.iter().map(|(name, field)| (name.clone(), field.value.clone())).collect();
                let stamps: Map<String, Json> = fields
                    .iter()
                    .map(|(name, field)| (name.clone(), field.stamp.to_string().into()))
                    .collect();
                json!({ "collection": collection, "id": id, "values": values, "stamps": stamps })
            }
            Record::Deleted => json!({ "collection": collection, "id": id, "deleted": true }),
        };
        by_collection.entry(collection).or_default().push(line);
    }
    Ok(by_collection.into_values().flatten().collect())
}

fn values(record: &Option<Record>) -> BTreeMap<&str, &Json> {
    match record {
        Some(Record::Live(fields)) => fields.iter().map(|(name, field)| (name.as_str(), &field.value)).collect(),
        Some(Record::Deleted) | None => BTreeMap::new(),
    }
}

fn state_name(record: Option<&Record>) -> &'static str {
    match record {
        None => "absent",
        Some(Record::Deleted) => "deleted",
        Some(Record::Live(_)) => "live",
    }
}

fn difference(diff: &RecordDiff) -> Json {
    let (before, after) = (values(&diff.before), values(&diff.after));
    let names: BTreeSet<&str> = before.keys().chain(after.keys()).copied().collect();
    let mut fields = Map::new();
    for name in names {
        let (was, is) = (before.get(name), after.get(name));
        if was == is {
            continue;
        }
        let mut sides = Map::new();
        if let Some(was) = was {
            sides.insert("before".into(), (*was).clone());
        }
        if let Some(is) = is {
            sides.insert("after".into(), (*is).clone());
        }
        fields.insert(name.into(), sides.into());
    }
    json!({
        "collection": diff.collection,
        "id": diff.id,
        "before": state_name(diff.before.as_ref()),
        "after": state_name(diff.after.as_ref()),
        "fields": fields,
    })
}
