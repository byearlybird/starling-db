use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value as Json, json};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("starling-cli-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_starlingdb"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Runs a command that must succeed, and returns the JSON it printed.
fn ok(args: &[&str]) -> Json {
    let output = run(args);
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Runs a command that must fail. Returns its exit code and what it printed on stderr.
fn fails(args: &[&str]) -> (i32, String) {
    let output = run(args);
    assert!(
        output.stdout.is_empty(),
        "{args:?} printed {}",
        String::from_utf8_lossy(&output.stdout)
    );
    (output.status.code().unwrap(), String::from_utf8(output.stderr).unwrap())
}

fn path(dir: &Path, name: &str) -> String {
    dir.join(name).to_str().unwrap().to_owned()
}

fn write(file: &str, writes: Json) -> Json {
    ok(&["write", file, &writes.to_string()])
}

fn todos(dir: &Path) -> String {
    todos_written(dir).0
}

/// Writes the file that `todos` returns. Returns its path and what its first write printed.
fn todos_written(dir: &Path) -> (String, Json) {
    let file = path(dir, "todos.starling");
    let written = write(
        &file,
        json!([
            { "op": "insert", "collection": "todos", "id": "t1", "values": { "title": "Buy milk", "done": false } },
            { "op": "insert", "collection": "todos", "id": "t2", "values": { "title": "Ship", "done": false, "tags": ["work"] } },
            { "op": "insert", "collection": "todos", "id": "t3", "values": { "title": "Book flights", "done": true } },
        ]),
    );
    assert_eq!(written["written"], 3);
    assert_eq!(written["created"], true);
    (file, written)
}

fn ids(changed: &Json) -> Vec<&str> {
    changed
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap())
        .collect()
}

#[test]
fn two_agents_branch_edit_and_merge_to_the_same_records() {
    let dir = temp_dir("agents");
    let main = todos(&dir);
    let (a, b) = (path(&dir, "a.starling"), path(&dir, "b.starling"));
    let branched = ok(&["branch", &main, &a]);
    ok(&["branch", &main, &b]);
    assert_eq!(branched["root"], ok(&["verify", &main])["root"]);
    assert_eq!(
        ok(&["changes", &a]),
        json!({ "since": "the branch was made or last merged", "changed": [] })
    );
    // The branch's starting point is kept beside it. Without it, every record counts as a change.
    let base = format!("{a}.base");
    let kept = std::fs::read(&base).unwrap();
    std::fs::remove_file(&base).unwrap();
    assert_eq!(ok(&["changes", &a])["since"], "the file was empty");
    std::fs::write(&base, kept).unwrap();

    // Both edit t1, in different fields. One deletes t3 while the other edits it. Each adds a record.
    write(
        &a,
        json!([
            { "op": "update", "collection": "todos", "id": "t1", "values": { "title": "Buy oat milk" } },
            { "op": "delete", "collection": "todos", "id": "t3" },
            { "op": "insert", "collection": "todos", "id": "a1", "values": { "title": "From a" } },
        ]),
    );
    write(
        &b,
        json!([
            { "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } },
            { "op": "update", "collection": "todos", "id": "t3", "values": { "title": "Book trains" } },
            { "op": "insert", "collection": "notes", "id": "b1", "values": { "text": "From b" } },
        ]),
    );

    // Each branch reports its own changes and nothing of the other's.
    assert_eq!(
        ok(&["changes", &a])["changed"],
        json!([
            { "collection": "todos", "id": "a1", "before": "absent", "after": "live", "fields": { "title": { "after": "From a" } } },
            { "collection": "todos", "id": "t1", "before": "live", "after": "live",
              "fields": { "title": { "before": "Buy milk", "after": "Buy oat milk" } } },
            { "collection": "todos", "id": "t3", "before": "live", "after": "deleted",
              "fields": { "done": { "before": true }, "title": { "before": "Book flights" } } },
        ])
    );
    assert_eq!(ids(&ok(&["changes", &b])["changed"]), ["b1", "t1", "t3"]);

    // A dry run says what a merge would change, and changes nothing.
    let before = ok(&["verify", &main])["root"].clone();
    let dry = ok(&["merge", &main, &a, "--dry-run"]);
    assert_eq!(dry["dryRun"], true);
    assert_eq!(ids(&dry["changed"]), ["a1", "t1", "t3"]);
    assert_eq!(ok(&["verify", &main])["root"], before);

    // Merged in either order, the two files end with the same records.
    let other = path(&dir, "other.starling");
    ok(&["branch", &main, &other]);
    let merged = ok(&["merge", &main, &a]);
    assert_eq!(merged["changed"], dry["changed"]);
    assert_eq!(merged["sameRecords"], true);
    let merged = ok(&["merge", &main, &b]);
    assert_eq!(ids(&merged["changed"]), ["b1", "t1"]); // t3 stays deleted, so b's edit of it changes nothing
    assert_eq!(merged["sameRecords"], false); // b lacks what a wrote
    ok(&["merge", &other, &b]);
    ok(&["merge", &other, &a]);
    assert_eq!(ok(&["verify", &other])["root"], merged["root"]);
    assert_eq!(ok(&["diff", &main, &other]), json!({ "sameRecords": true, "differences": [] }));

    // Both edits of t1 were kept, and the deletion won.
    assert_eq!(
        ok(&["get", &main, "todos", "t1"]),
        json!({ "kind": "live", "values": { "title": "Buy oat milk", "done": true } })
    );
    assert_eq!(ok(&["get", &main, "todos", "t3"]), json!({ "kind": "deleted" }));
    assert_eq!(ok(&["get", &main, "todos", "nope"]), json!({ "kind": "absent" }));

    // A merge the other way brings a branch up to date.
    assert_eq!(ok(&["diff", &main, &b])["sameRecords"], false);
    assert_eq!(ok(&["merge", &b, &main])["sameRecords"], true);
}

#[test]
fn each_write_has_a_name_of_its_own_so_any_copy_merges() {
    let dir = temp_dir("devices");
    let main = todos(&dir);
    let update = json!({ "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } });
    let (first, second) = (write(&main, update.clone()), write(&main, update));
    assert_ne!(first["device"], second["device"]);
    assert_eq!(first["created"], false);
    assert!(!Path::new(&format!("{main}.device")).exists());

    // Copied as git or `cp` copies a file, not by `branch`. The copies write the same field of the
    // same record from the same start. They still never carry one stamp for two values.
    let (start, copy) = (path(&dir, "start.starling"), path(&dir, "copy.starling"));
    std::fs::copy(&main, &start).unwrap();
    std::fs::copy(&main, &copy).unwrap();
    write(
        &main,
        json!({ "op": "update", "collection": "todos", "id": "t2", "values": { "title": "Ship today" } }),
    );
    write(
        &copy,
        json!({ "op": "update", "collection": "todos", "id": "t2", "values": { "title": "Ship tomorrow" } }),
    );
    let stamp = |file: &str| {
        let dumped = String::from_utf8(run(&["dump", file]).stdout).unwrap();
        let t2: Json = dumped
            .lines()
            .map(|line| serde_json::from_str::<Json>(line).unwrap())
            .find(|line| line["id"] == "t2")
            .unwrap();
        t2["stamps"]["title"].clone()
    };
    assert_ne!(stamp(&main), stamp(&copy));

    // `--base` names where both started. No `.base` file says so here.
    let (one, two) = (path(&dir, "one.starling"), path(&dir, "two.starling"));
    std::fs::copy(&main, &one).unwrap();
    std::fs::copy(&copy, &two).unwrap();
    let base = format!("--base={start}");
    let merged = ok(&["merge", &one, &copy, &base]);
    let conflicts = merged["conflicts"].as_array().unwrap();
    assert_eq!((conflicts.len(), &merged["base"]), (1, &json!(start)));
    assert_eq!(
        (&conflicts[0]["ours"], &conflicts[0]["theirs"]),
        (&json!("Ship today"), &json!("Ship tomorrow"))
    );
    ok(&["merge", &two, &main, &base]);
    assert_eq!(ok(&["verify", &one])["root"], ok(&["verify", &two])["root"]);

    assert_eq!(fails(&["merge", &one, &two, "--base="]).0, 2);
    assert_eq!(fails(&["query", &one, "todos", &base]).0, 2);
    assert_eq!(
        fails(&["merge", &one, &two, &format!("--base={}", path(&dir, "none.starling"))]).0,
        1
    );
}

/// Git merges a database file through `starlingdb merge`, when it is set up as the README says.
#[test]
fn git_merges_a_database_file_through_starling() {
    let dir = temp_dir("git");
    let git = |args: &[&str]| {
        let output = Command::new("git").args(args).current_dir(&dir).output();
        match output {
            Ok(output) => {
                assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
                true
            }
            Err(_) => false,
        }
    };
    if !git(&["init", "-q", "-b", "main"]) {
        eprintln!("skipped: no git");
        return;
    }
    let starlingdb = env!("CARGO_BIN_EXE_starlingdb");
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "test"]);
    git(&["config", "merge.starling.driver", &format!("{starlingdb} merge %A %B --base=%O >&2")]);
    git(&["config", "diff.starling.textconv", &format!("{starlingdb} dump")]);
    std::fs::write(dir.join(".gitattributes"), "*.starling merge=starling diff=starling\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "*.starling.base*\n").unwrap();
    let file = todos(&dir);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "todos"]);
    git(&["checkout", "-qb", "agent"]);
    write(
        &file,
        json!({ "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } }),
    );
    git(&["commit", "-qam", "agent"]);
    git(&["checkout", "-q", "main"]);
    write(
        &file,
        json!({ "op": "update", "collection": "todos", "id": "t1", "values": { "title": "Buy oat milk" } }),
    );
    git(&["commit", "-qam", "main"]);

    let diff = Command::new("git")
        .args(["diff", "HEAD~1", "HEAD"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&diff.stdout).contains("+{\"collection\":\"todos\",\"id\":\"t1\""));

    let merge = Command::new("git")
        .args(["merge", "agent", "-m", "merge"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(merge.status.success(), "{}", String::from_utf8_lossy(&merge.stderr));
    assert!(String::from_utf8_lossy(&merge.stderr).contains("\"conflicts\":[]"));
    assert_eq!(
        ok(&["get", &file, "todos", "t1"])["values"],
        json!({ "title": "Buy oat milk", "done": true })
    );
}

#[test]
fn reads_describe_query_and_dump_what_a_file_holds() {
    let dir = temp_dir("reads");
    let (file, written) = todos_written(&dir);
    write(&file, json!({ "op": "delete", "collection": "todos", "id": "t3" }));

    let described = ok(&["describe", &file]);
    assert_eq!(
        described["collections"],
        json!([{
            "name": "todos",
            "records": 2,
            "deleted": 1,
            "fields": {
                "done": { "records": 2, "types": ["boolean"] },
                "tags": { "records": 1, "types": ["array"] },
                "title": { "records": 2, "types": ["string"] },
            },
            "sample": [
                { "id": "t1", "values": { "title": "Buy milk", "done": false } },
                { "id": "t2", "values": { "title": "Ship", "done": false, "tags": ["work"] } },
            ],
        }])
    );

    assert_eq!(ids(&ok(&["query", &file, "todos"])), ["t1", "t2"]);
    let found = ok(&["query", &file, "todos", r#"{ "where": { "tags": { "contains": "work" } } }"#]);
    assert_eq!(
        found,
        json!([{ "id": "t2", "values": { "title": "Ship", "done": false, "tags": ["work"] } }])
    );
    let found = ok(&[
        "query",
        &file,
        "todos",
        r#"{ "orderBy": { "field": "title", "direction": "desc" }, "limit": 1 }"#,
    ]);
    assert_eq!(ids(&found), ["t2"]);

    let dumped = run(&["dump", &file]);
    let lines: Vec<Json> = String::from_utf8(dumped.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let stamp = format!("1.{}", written["device"].as_str().unwrap());
    assert_eq!(
        lines,
        [
            json!({ "collection": "todos", "id": "t1", "values": { "title": "Buy milk", "done": false }, "stamps": { "title": stamp, "done": stamp } }),
            json!({ "collection": "todos", "id": "t2", "values": { "title": "Ship", "done": false, "tags": ["work"] },
                    "stamps": { "title": stamp, "done": stamp, "tags": stamp } }),
            json!({ "collection": "todos", "id": "t3", "deleted": true }),
        ]
    );
}

#[test]
fn a_failed_write_writes_nothing_and_mistakes_are_refused() {
    let dir = temp_dir("failures");
    let file = todos(&dir);
    let root = ok(&["verify", &file])["root"].clone();

    // The second write fails, so the first is not kept either.
    let writes = json!([
        { "op": "insert", "collection": "todos", "id": "t9", "values": { "title": "New" } },
        { "op": "insert", "collection": "todos", "id": "t1", "values": { "title": "Taken" } },
    ]);
    let (code, message) = fails(&["write", &file, &writes.to_string()]);
    assert_eq!(code, 1);
    assert!(message.contains("todos/t1 already exists"), "{message}");
    assert_eq!(ok(&["verify", &file])["root"], root);

    // A path with no file is refused, not made.
    let missing = path(&dir, "missing.starling");
    for args in [
        vec!["describe", &missing],
        vec!["query", &missing, "todos"],
        vec!["branch", &missing, &path(&dir, "x.starling")],
    ] {
        let (code, message) = fails(&args);
        assert_eq!(code, 1);
        assert!(message.contains("there is no database file"), "{message}");
    }
    assert!(!Path::new(&missing).exists());

    let (code, message) = fails(&["branch", &file, &file]);
    assert_eq!(code, 1);
    assert!(message.contains("is already there"), "{message}");

    for command in ["diff", "merge"] {
        let (code, message) = fails(&[command, &file, &file]);
        assert_eq!(code, 1);
        assert!(message.contains("are the same file"), "{message}");
    }

    assert_eq!(fails(&["query", &file, "todos", "not json"]).0, 1);
    assert_eq!(fails(&["query", &file]).0, 2);
    assert_eq!(fails(&["frobnicate", &file]).0, 2);
    assert_eq!(fails(&["describe", &file, "--dry-run"]).0, 2);
}

#[test]
fn write_reads_stdin_when_given_no_writes() {
    use std::io::Write;
    let dir = temp_dir("stdin");
    let file = path(&dir, "notes.starling");
    let mut child = Command::new(env!("CARGO_BIN_EXE_starlingdb"))
        .args(["write", &file])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let write = json!({ "op": "insert", "collection": "notes", "id": "n1", "values": { "text": "hi" } });
    child.stdin.take().unwrap().write_all(write.to_string().as_bytes()).unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert_eq!(
        ok(&["get", &file, "notes", "n1"]),
        json!({ "kind": "live", "values": { "text": "hi" } })
    );
}

#[test]
fn a_merge_reports_the_edits_it_drops() {
    let dir = temp_dir("conflicts");
    let main = todos(&dir);
    let agent = path(&dir, "agent.starling");
    ok(&["branch", &main, &agent]);
    write(
        &agent,
        json!([
            { "op": "update", "collection": "todos", "id": "t1", "values": { "title": "Buy oat milk", "done": true } },
            { "op": "update", "collection": "todos", "id": "t2", "values": { "title": "Ship it", "done": true } },
            { "op": "update", "collection": "todos", "id": "t3", "values": { "title": "Book trains" } },
            { "op": "insert", "collection": "todos", "id": "n1", "values": { "title": "From the agent" } },
        ]),
    );
    write(
        &main,
        json!([
            // The same field as the agent, set to another value. One of the two is dropped.
            { "op": "update", "collection": "todos", "id": "t1", "values": { "title": "Buy soy milk" } },
            // The same field, set to the same value. Nothing is lost.
            { "op": "update", "collection": "todos", "id": "t2", "values": { "done": true } },
            // A deletion wins, so the agent's edit of t3 goes with it.
            { "op": "delete", "collection": "todos", "id": "t3" },
            // The same new ID on both sides. There is no base to compare with.
            { "op": "insert", "collection": "todos", "id": "n1", "values": { "title": "From a person" } },
        ]),
    );

    let dry = ok(&["merge", &main, &agent, "--dry-run"]);
    assert_eq!(dry["base"], format!("{agent}.base"));
    let conflicts = dry["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 3, "{conflicts:#?}");
    // In key order: n1, t1, t3.
    let n1 = &conflicts[0];
    assert_eq!((&n1["id"], &n1["field"], n1.get("base")), (&json!("n1"), &json!("title"), None));
    let t1 = &conflicts[1];
    assert_eq!(
        (&t1["id"], &t1["field"], &t1["base"], &t1["ours"], &t1["theirs"]),
        (
            &json!("t1"),
            &json!("title"),
            &json!("Buy milk"),
            &json!("Buy soy milk"),
            &json!("Buy oat milk")
        )
    );
    let t3 = &conflicts[2];
    assert_eq!(
        t3,
        &json!({ "collection": "todos", "id": "t3", "deletedBy": "ours", "dropped": { "title": "Book trains" }, "kept": "ours" })
    );

    // The merge itself holds the value that it kept, whichever side the value came from.
    for conflict in &conflicts[..2] {
        let kept = &conflict[conflict["kept"].as_str().unwrap()];
        let field = conflict["field"].as_str().unwrap();
        let merged = values_after_merge(&dir, &main, &agent, conflict["id"].as_str().unwrap());
        assert_eq!(&merged[field], kept);
    }

    // Merging the other way drops the same edits, and says so from that side.
    let back = ok(&["merge", &agent, &main, "--dry-run"]);
    let back = back["conflicts"].as_array().unwrap();
    assert_eq!(back.len(), 3);
    assert_eq!((&back[1]["ours"], &back[1]["theirs"]), (&t1["theirs"], &t1["ours"]));
    assert_eq!(back[1]["kept"], if t1["kept"] == "ours" { "theirs" } else { "ours" });
    assert_eq!(back[2]["deletedBy"], "theirs");

    // The merge reports what its dry run did.
    let merged = ok(&["merge", &main, &agent]);
    assert_eq!(merged["conflicts"], dry["conflicts"]);

    // Two files that are not branches have no base. So the merge cannot tell which edits conflict.
    let (one, two) = (path(&dir, "one.starling"), path(&dir, "two.starling"));
    write(
        &one,
        json!({ "op": "insert", "collection": "todos", "id": "x", "values": { "title": "one" } }),
    );
    write(
        &two,
        json!({ "op": "insert", "collection": "todos", "id": "x", "values": { "title": "two" } }),
    );
    let unrelated = ok(&["merge", &one, &two, "--dry-run"]);
    assert_eq!((&unrelated["base"], &unrelated["conflicts"]), (&Json::Null, &Json::Null));
}

/// Merges `other` into a copy of `file`, and returns the record's values from the copy. Both files
/// stay as they are.
fn values_after_merge(dir: &Path, file: &str, other: &str, id: &str) -> Json {
    let copy = path(dir, &format!("check-{id}.starling"));
    std::fs::copy(file, &copy).unwrap();
    ok(&["merge", &copy, other]);
    ok(&["get", &copy, "todos", id])["values"].clone()
}

#[test]
fn a_merge_moves_the_base_so_settled_conflicts_stay_settled() {
    let dir = temp_dir("base-moves");
    let main = todos(&dir);
    let agent = path(&dir, "agent.starling");
    ok(&["branch", &main, &agent]);
    let update = |file: &str, values: Json| write(file, json!({ "op": "update", "collection": "todos", "id": "t1", "values": values }));
    update(&agent, json!({ "title": "Buy oat milk" }));
    update(&main, json!({ "title": "Buy soy milk" }));

    let first = ok(&["merge", &main, &agent]);
    assert_eq!(first["conflicts"].as_array().unwrap().len(), 1);
    assert_eq!(first["baseMoved"], true);

    // The agent goes on, and touches only `done`. The title settled above is not a conflict again,
    // whichever side kept it.
    update(&agent, json!({ "done": true }));
    let second = ok(&["merge", &main, &agent]);
    assert_eq!(second["conflicts"], json!([]), "{second:#}");
    assert_eq!(ids(&second["changed"]), ["t1"]);

    // What the agent takes in from main is not its own work.
    write(
        &main,
        json!({ "op": "insert", "collection": "todos", "id": "m1", "values": { "title": "From main" } }),
    );
    let pulled = ok(&["merge", &agent, &main]);
    assert_eq!(pulled["baseMoved"], true);
    assert_eq!(ok(&["changes", &agent])["changed"], json!([]));
    update(&agent, json!({ "title": "Buy rice milk" }));
    assert_eq!(ids(&ok(&["changes", &agent])["changed"]), ["t1"]);

    // A merge with a file the agent did not branch from leaves its base where it was.
    let other_copy = path(&dir, "other-copy.starling");
    std::fs::copy(&main, &other_copy).unwrap();
    let before = std::fs::read(format!("{agent}.base")).unwrap();
    assert_eq!(ok(&["merge", &other_copy, &agent])["baseMoved"], false);
    assert_eq!(std::fs::read(format!("{agent}.base")).unwrap(), before);

    // A dry run moves nothing, and a `--base` the merge is given is only read.
    let base = format!("{agent}.base");
    let before = std::fs::read(&base).unwrap();
    assert_eq!(ok(&["merge", &main, &agent, "--dry-run"])["dryRun"], true);
    assert_eq!(std::fs::read(&base).unwrap(), before);
    let given = path(&dir, "given.starling");
    std::fs::copy(&main, &given).unwrap();
    let given_before = std::fs::read(&given).unwrap();
    let copy = path(&dir, "copy.starling");
    std::fs::copy(&main, &copy).unwrap();
    let merged = ok(&["merge", &copy, &agent, &format!("--base={given}")]);
    assert_eq!(merged["baseMoved"], false);
    assert_eq!(std::fs::read(&given).unwrap(), given_before);
    // Git's ancestor for a file that both branches added is empty. It stays empty.
    let empty = path(&dir, "empty");
    std::fs::write(&empty, b"").unwrap();
    ok(&["merge", &copy, &agent, &format!("--base={empty}")]);
    assert_eq!(std::fs::metadata(&empty).unwrap().len(), 0);
}

#[test]
fn a_lone_double_dash_ends_the_flags() {
    let dir = temp_dir("double-dash");
    let file = path(&dir, "odd.starling");
    write(
        &file,
        json!({ "op": "insert", "collection": "c", "id": "--odd", "values": { "n": 1 } }),
    );
    assert_eq!(fails(&["get", &file, "c", "--odd"]).0, 2);
    assert_eq!(ok(&["get", &file, "c", "--", "--odd"])["values"], json!({ "n": 1 }));
    assert_eq!(ok(&["get", "--", &file, "c", "--odd"])["kind"], "live");

    let help = run(&["-h"]);
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout).unwrap().starts_with("starlingdb:"));
}
