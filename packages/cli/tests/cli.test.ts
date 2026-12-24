// Runs the built `dist/cli.js`, as a person or an agent would, so build the package before this.
import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, setDefaultTimeout, test } from "bun:test";

type Json = any;

// Each test starts a process per command, which a slow machine cannot finish in the default 5 seconds.
setDefaultTimeout(30_000);

const hasGit = !spawnSync("git", ["--version"]).error;
const cli = fileURLToPath(new URL("../dist/cli.js", import.meta.url));

function tempDir(name: string): string {
  return mkdtempSync(join(tmpdir(), `starlingdb-cli-${name}-`));
}

function run(args: string[], input?: string) {
  const result = spawnSync("node", [cli, ...args], {
    input: input ?? "",
    encoding: "utf8",
  });
  return { code: result.status, stdout: result.stdout, stderr: result.stderr };
}

/** Runs a command that must succeed, and returns the JSON it printed. */
function ok(args: string[]): Json {
  const output = run(args);
  expect(output.code, `${args.join(" ")}: ${output.stderr}`).toBe(0);
  return JSON.parse(output.stdout);
}

/** Runs a command that must fail with exit code `code`, print nothing on stdout, and say `message` on stderr. */
function fails(args: string[], code: number, message = "") {
  const output = run(args);
  expect(output.stdout, `${args.join(" ")} printed ${output.stdout}`).toBe("");
  expect(output.code, args.join(" ")).toBe(code);
  expect(output.stderr).toContain(message);
}

function write(file: string, writes: Json): Json {
  return ok(["write", file, JSON.stringify(writes)]);
}

/** Writes a file of three todos. Returns its path and what the write printed. */
function todos(dir: string): [string, Json] {
  const file = join(dir, "todos.starling");
  const written = write(file, [
    { op: "insert", collection: "todos", id: "t1", values: { title: "Buy milk", done: false } },
    {
      op: "insert",
      collection: "todos",
      id: "t2",
      values: { title: "Ship", done: false, tags: ["work"] },
    },
    { op: "insert", collection: "todos", id: "t3", values: { title: "Book flights", done: true } },
  ]);
  expect(written.written).toBe(3);
  expect(written.created).toBe(true);
  return [file, written];
}

function ids(changed: Json[]): string[] {
  return changed.map((record) => record.id);
}

function dumped(file: string): Json[] {
  return run(["dump", file])
    .stdout.split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
}

test("two agents copy, edit and merge to the same records", () => {
  const dir = tempDir("agents");
  const [main] = todos(dir);
  const [a, b] = [join(dir, "a.starling"), join(dir, "b.starling")];
  copyFileSync(main, a);
  copyFileSync(main, b);
  expect(ok(["diff", main, a])).toEqual({ sameRecords: true, differences: [] });

  // Both edit t1, in different fields. One deletes t3 while the other edits it. Each adds a record.
  write(a, [
    { op: "update", collection: "todos", id: "t1", values: { title: "Buy oat milk" } },
    { op: "delete", collection: "todos", id: "t3" },
    { op: "insert", collection: "todos", id: "a1", values: { title: "From a" } },
  ]);
  write(b, [
    { op: "update", collection: "todos", id: "t1", values: { done: true } },
    { op: "update", collection: "todos", id: "t3", values: { title: "Book trains" } },
    { op: "insert", collection: "notes", id: "b1", values: { text: "From b" } },
  ]);

  // Against main, each copy shows its own changes and nothing of the other's.
  expect(ok(["diff", main, a]).differences).toEqual([
    {
      collection: "todos",
      id: "a1",
      before: "absent",
      after: "live",
      fields: { title: { after: "From a" } },
    },
    {
      collection: "todos",
      id: "t1",
      before: "live",
      after: "live",
      fields: { title: { before: "Buy milk", after: "Buy oat milk" } },
    },
    {
      collection: "todos",
      id: "t3",
      before: "live",
      after: "deleted",
      fields: { done: { before: true }, title: { before: "Book flights" } },
    },
  ]);
  expect(ids(ok(["diff", main, b]).differences)).toEqual(["b1", "t1", "t3"]);

  // A dry run says what a merge would change, and changes nothing.
  const before = ok(["verify", main]).root;
  const dry = ok(["merge", main, a, "--dry-run"]);
  expect(dry.dryRun).toBe(true);
  expect(ids(dry.changed)).toEqual(["a1", "t1", "t3"]);
  expect(ok(["verify", main]).root).toEqual(before);

  // Merged in either order, the two files end with the same records.
  const other = join(dir, "other.starling");
  copyFileSync(main, other);
  let merged = ok(["merge", main, a]);
  expect(merged.changed).toEqual(dry.changed);
  expect(merged.sameRecords).toBe(true);
  merged = ok(["merge", main, b]);
  expect(ids(merged.changed)).toEqual(["b1", "t1"]); // t3 stays deleted, so b's edit of it changes nothing
  expect(merged.sameRecords).toBe(false); // b lacks what a wrote
  ok(["merge", other, b]);
  ok(["merge", other, a]);
  expect(ok(["verify", other]).root).toEqual(merged.root);
  expect(ok(["diff", main, other])).toEqual({ sameRecords: true, differences: [] });

  // Both edits of t1 were kept, and the deletion won.
  expect(ok(["get", main, "todos", "t1"])).toEqual({
    kind: "live",
    values: { title: "Buy oat milk", done: true },
  });
  expect(ok(["get", main, "todos", "t3"])).toEqual({ kind: "deleted" });
  expect(ok(["get", main, "todos", "nope"])).toEqual({ kind: "absent" });

  // A merge the other way brings a copy up to date.
  expect(ok(["diff", main, b]).sameRecords).toBe(false);
  expect(ok(["merge", b, main]).sameRecords).toBe(true);

  // No file is left locked.
  expect(existsSync(`${main}.lock`)).toBe(false);
});

test("each write has a name of its own, so any copy merges", () => {
  const dir = tempDir("devices");
  const [main] = todos(dir);
  const update = { op: "update", collection: "todos", id: "t1", values: { done: true } };
  const [first, second] = [write(main, update), write(main, update)];
  expect(first.device).not.toEqual(second.device);
  expect(first.created).toBe(false);

  // The copies write the same field of the same record from the
  // same start. They still never carry one stamp for two values.
  const [start, copy] = [join(dir, "start.starling"), join(dir, "copy.starling")];
  copyFileSync(main, start);
  copyFileSync(main, copy);
  write(main, { op: "update", collection: "todos", id: "t2", values: { title: "Ship today" } });
  write(copy, { op: "update", collection: "todos", id: "t2", values: { title: "Ship tomorrow" } });
  const stamp = (file: string) => dumped(file).find((line) => line.id === "t2").stamps.title;
  expect(stamp(main)).not.toEqual(stamp(copy));

  // `--base` names where both started.
  const [one, two] = [join(dir, "one.starling"), join(dir, "two.starling")];
  copyFileSync(main, one);
  copyFileSync(copy, two);
  const base = `--base=${start}`;
  const merged = ok(["merge", one, copy, base]);
  expect(merged.conflicts.length).toBe(1);
  expect([merged.conflicts[0].ours, merged.conflicts[0].theirs]).toEqual([
    "Ship today",
    "Ship tomorrow",
  ]);
  ok(["merge", two, main, base]);
  expect(ok(["verify", one]).root).toEqual(ok(["verify", two]).root);

  fails(["merge", one, two, "--base="], 2);
  fails(["query", one, "todos", base], 2);
  fails(["merge", one, two, `--base=${join(dir, "none.starling")}`], 1);
});

/** Git merges a database file through `starlingdb merge`, when it is set up as `starlingdb help` says. */
test.skipIf(!hasGit)("git merges a database file through starlingdb", () => {
  const dir = tempDir("git");
  const git = (...args: string[]) => {
    const result = spawnSync("git", args, { cwd: dir, encoding: "utf8" });
    expect(result.status, `git ${args.join(" ")}: ${result.stderr}`).toBe(0);
    return result;
  };
  git("init", "-q", "-b", "main");
  const starlingdb = `node "${cli}"`;
  git("config", "user.email", "test@example.com");
  git("config", "user.name", "test");
  git("config", "merge.starling.driver", `${starlingdb} merge %A %B --base=%O >&2`);
  git("config", "diff.starling.textconv", `${starlingdb} dump`);
  writeFileSync(join(dir, ".gitattributes"), "*.starling merge=starling diff=starling\n");
  writeFileSync(join(dir, ".gitignore"), "*.lock\n");
  const [file] = todos(dir);
  git("add", "-A");
  git("commit", "-qm", "todos");
  git("checkout", "-qb", "agent");
  write(file, { op: "update", collection: "todos", id: "t1", values: { done: true } });
  git("commit", "-qam", "agent");
  git("checkout", "-q", "main");
  write(file, { op: "update", collection: "todos", id: "t1", values: { title: "Buy oat milk" } });
  git("commit", "-qam", "main");

  expect(git("diff", "HEAD~1", "HEAD").stdout).toContain('+{"collection":"todos","id":"t1"');

  const merge = git("merge", "agent", "-m", "merge");
  expect(merge.stderr).toContain('"conflicts":[]');
  expect(ok(["get", file, "todos", "t1"]).values).toEqual({ title: "Buy oat milk", done: true });
});

test("describe, query and dump read what a file holds", () => {
  const dir = tempDir("reads");
  const [file, written] = todos(dir);
  write(file, { op: "delete", collection: "todos", id: "t3" });

  expect(ok(["describe", file]).collections).toEqual([
    {
      name: "todos",
      records: 2,
      deleted: 1,
      fields: {
        done: { records: 2, types: ["boolean"] },
        tags: { records: 1, types: ["array"] },
        title: { records: 2, types: ["string"] },
      },
      sample: [
        { id: "t1", values: { title: "Buy milk", done: false } },
        { id: "t2", values: { title: "Ship", done: false, tags: ["work"] } },
      ],
    },
  ]);

  expect(ids(ok(["query", file, "todos"]))).toEqual(["t1", "t2"]);
  expect(ok(["query", file, "todos", '{ "where": { "tags": { "contains": "work" } } }'])).toEqual([
    { id: "t2", values: { title: "Ship", done: false, tags: ["work"] } },
  ]);
  const found = ok(["query", file, "todos", '{ "orderBy": { "title": "desc" }, "limit": 1 }']);
  expect(ids(found)).toEqual(["t2"]);

  const stamp = `1.${written.device}`;
  expect(dumped(file)).toEqual([
    {
      collection: "todos",
      id: "t1",
      values: { title: "Buy milk", done: false },
      stamps: { title: stamp, done: stamp },
    },
    {
      collection: "todos",
      id: "t2",
      values: { title: "Ship", done: false, tags: ["work"] },
      stamps: { title: stamp, done: stamp, tags: stamp },
    },
    { collection: "todos", id: "t3", deleted: true },
  ]);
});

test("a failed write writes nothing, and mistakes are refused", () => {
  const dir = tempDir("failures");
  const [file] = todos(dir);
  const root = ok(["verify", file]).root;

  // The second write fails, so the first is not kept either.
  const writes = [
    { op: "insert", collection: "todos", id: "t9", values: { title: "New" } },
    { op: "insert", collection: "todos", id: "t1", values: { title: "Taken" } },
  ];
  fails(["write", file, JSON.stringify(writes)], 1, "todos/t1 already exists");
  expect(ok(["verify", file]).root).toEqual(root);

  // A path with no file is refused, not made.
  const missing = join(dir, "missing.starling");
  for (const args of [
    ["describe", missing],
    ["query", missing, "todos"],
  ]) {
    fails(args, 1, "there is no database file");
  }
  expect(existsSync(missing)).toBe(false);

  for (const command of ["diff", "merge"]) {
    fails([command, file, file], 1, "are the same file");
  }

  fails(["query", file, "todos", "not json"], 1);
  fails(["query", file], 2);
  fails(["frobnicate", file], 2);
  fails(["describe", file, "--dry-run"], 2);
});

test("write reads stdin when given no writes", () => {
  const dir = tempDir("stdin");
  const file = join(dir, "notes.starling");
  const insert = { op: "insert", collection: "notes", id: "n1", values: { text: "hi" } };
  expect(run(["write", file], JSON.stringify(insert)).code).toBe(0);
  expect(ok(["get", file, "notes", "n1"])).toEqual({ kind: "live", values: { text: "hi" } });
});

test("a merge reports the edits it drops", () => {
  const dir = tempDir("conflicts");
  const [main] = todos(dir);
  const [agent, start] = [join(dir, "agent.starling"), join(dir, "start.starling")];
  copyFileSync(main, agent);
  copyFileSync(main, start);
  const base = `--base=${start}`;
  write(agent, [
    { op: "update", collection: "todos", id: "t1", values: { title: "Buy oat milk", done: true } },
    { op: "update", collection: "todos", id: "t2", values: { title: "Ship it", done: true } },
    { op: "update", collection: "todos", id: "t3", values: { title: "Book trains" } },
    { op: "insert", collection: "todos", id: "n1", values: { title: "From the agent" } },
  ]);
  write(main, [
    // The same field as the agent, set to another value. One of the two is dropped.
    { op: "update", collection: "todos", id: "t1", values: { title: "Buy soy milk" } },
    // The same field, set to the same value. Nothing is lost.
    { op: "update", collection: "todos", id: "t2", values: { done: true } },
    // A deletion wins, so the agent's edit of t3 goes with it.
    { op: "delete", collection: "todos", id: "t3" },
    // The same new ID on both sides. There is no base to compare with.
    { op: "insert", collection: "todos", id: "n1", values: { title: "From a person" } },
  ]);

  const dry = ok(["merge", main, agent, base, "--dry-run"]);
  const conflicts = dry.conflicts;
  expect(conflicts.length).toBe(3);
  // In key order: n1, t1, t3.
  const [n1, t1, t3] = conflicts;
  expect([n1.id, n1.field, "base" in n1]).toEqual(["n1", "title", false]);
  expect([t1.id, t1.field, t1.base, t1.ours, t1.theirs]).toEqual([
    "t1",
    "title",
    "Buy milk",
    "Buy soy milk",
    "Buy oat milk",
  ]);
  expect(t3).toEqual({
    collection: "todos",
    id: "t3",
    deletedBy: "ours",
    dropped: { title: "Book trains" },
    kept: "ours",
  });

  // The merge itself holds the value that it kept, whichever side the value came from.
  for (const conflict of conflicts.slice(0, 2)) {
    const merged = valuesAfterMerge(dir, main, agent, conflict.id);
    expect(merged[conflict.field]).toEqual(conflict[conflict.kept]);
  }

  // Merging the other way drops the same edits, and says so from that side.
  const back = ok(["merge", agent, main, base, "--dry-run"]).conflicts;
  expect(back.length).toBe(3);
  expect([back[1].ours, back[1].theirs]).toEqual([t1.theirs, t1.ours]);
  expect(back[1].kept).toBe(t1.kept === "ours" ? "theirs" : "ours");
  expect(back[2].deletedBy).toBe("theirs");

  // The merge reports what its dry run did.
  expect(ok(["merge", main, agent, base]).conflicts).toEqual(dry.conflicts);

  // Without a base, the merge cannot tell which edits conflict.
  const [one, two] = [join(dir, "one.starling"), join(dir, "two.starling")];
  write(one, { op: "insert", collection: "todos", id: "x", values: { title: "one" } });
  write(two, { op: "insert", collection: "todos", id: "x", values: { title: "two" } });
  const unrelated = ok(["merge", one, two, "--dry-run"]);
  expect(unrelated.conflicts).toBeNull();
});

/** Merges `other` into a copy of `file`, and returns the record's values from the copy. Both files stay as they are. */
function valuesAfterMerge(dir: string, file: string, other: string, id: string): Json {
  const copy = join(dir, `check-${id}.starling`);
  copyFileSync(file, copy);
  ok(["merge", copy, other]);
  return ok(["get", copy, "todos", id]).values;
}

test("a merge only reads its base", () => {
  const dir = tempDir("base-read");
  const [main] = todos(dir);
  const [agent, given] = [join(dir, "agent.starling"), join(dir, "given.starling")];
  copyFileSync(main, agent);
  copyFileSync(main, given);
  write(agent, { op: "update", collection: "todos", id: "t1", values: { done: true } });
  const before = readFileSync(given);
  ok(["merge", main, agent, `--base=${given}`]);
  expect(readFileSync(given)).toEqual(before);
  expect(existsSync(`${given}.lock`)).toBe(false);
  // Git's ancestor for a file that both branches added is empty. It stays empty.
  const empty = join(dir, "empty");
  writeFileSync(empty, "");
  expect(ok(["merge", agent, main, `--base=${empty}`]).conflicts).toEqual([]);
  expect(statSync(empty).size).toBe(0);
});

test("a lone double dash ends the flags", () => {
  const dir = tempDir("double-dash");
  const file = join(dir, "odd.starling");
  write(file, { op: "insert", collection: "c", id: "--odd", values: { n: 1 } });
  fails(["get", file, "c", "--odd"], 2);
  expect(ok(["get", file, "c", "--", "--odd"]).values).toEqual({ n: 1 });
  expect(ok(["get", "--", file, "c", "--odd"]).kind).toBe("live");

  const help = run(["-h"]);
  expect(help.code).toBe(0);
  expect(help.stdout.startsWith("starlingdb:")).toBe(true);

  const version = run(["--version"]);
  expect(version.code).toBe(0);
  expect(version.stdout.trim()).toMatch(/^\d+\.\d+\.\d+/);
});
