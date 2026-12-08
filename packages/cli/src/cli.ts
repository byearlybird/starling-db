#!/usr/bin/env node
// `starlingdb`, the command line tool over StarlingDB files. help.ts documents each command.
import { randomBytes } from "node:crypto";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { Db, diskFile, memoryFile } from "@starlingdb/core/node";
import { recordDiff, recordFields } from "@starlingdb/core/wasm";
import type { Change, Changed, Json, Query, RecordDiff, Tx, Untyped } from "@starlingdb/core/wasm";
import { HELP } from "./help";

/** The device name for opening a file that the command never writes to. So this name never reaches a stamp. */
const READER = "starlingdb-cli";

/**
 * The calls that the engine has besides its public ones, which apps do not use. The command line
 * needs them to merge one way and to print every record as it is stored.
 */
type Engine = Db & {
  mergeFrom(other: Db): (Changed & { before?: string; after: string })[];
  changes(): Change[];
};

/** One write, as the `write` command takes it. */
type Write =
  | { op: "insert" | "update"; collection: string; id: string; values: Json }
  | { op: "delete"; collection: string; id: string };

/** A mistake in how the command was called. It exits 2. Any other error exits 1. */
class Usage extends Error {}

type JsonObject = { [key: string]: Json };
type Output = { value: Json } | { lines: Json[] } | { text: string };

type Command = { shape: string; arities: number[]; run: (args: string[], flags: Flags) => Output };
type Flags = { dryRun: boolean; base?: string };

const COMMANDS: Record<string, Command> = {
  describe: { shape: "<file>", arities: [1], run: ([file]) => ({ value: describe(file) }) },
  get: {
    shape: "<file> <collection> <id>",
    arities: [3],
    run: ([file, collection, id]) => ({ value: get(file, collection, id) }),
  },
  query: {
    shape: "<file> <collection> [<query>]",
    arities: [2, 3],
    run: ([file, collection, options]) => ({ value: query(file, collection, options) }),
  },
  write: {
    shape: "<file> [<writes>]",
    arities: [1, 2],
    run([file, writes]) {
      if (writes === undefined && process.stdin.isTTY) {
        throw usage("write", "<file> <writes>, or the writes on stdin");
      }
      return { value: write(file, writes ?? readFileSync(0, "utf8")) };
    },
  },
  diff: {
    shape: "<file> <other-file>",
    arities: [2],
    run: ([file, other]) => ({ value: diff(file, other) }),
  },
  merge: {
    shape: "<file> <other-file> [--dry-run] [--base=<file>]",
    arities: [2],
    run: ([file, other], { base, dryRun }) => ({ value: merge(file, other, base, dryRun) }),
  },
  verify: { shape: "<file>", arities: [1], run: ([file]) => ({ value: verify(file) }) },
  dump: { shape: "<file>", arities: [1], run: ([file]) => ({ lines: dump(file) }) },
};

function usage(command: string, shape: string): Usage {
  return new Usage(`usage: starlingdb ${command} ${shape}`);
}

function run(args: string[]): Output {
  const end = args.includes("--") ? args.indexOf("--") : args.length;
  const flags = args.slice(0, end).filter((arg) => arg.startsWith("--"));
  const words = [
    ...args.slice(0, end).filter((arg) => !arg.startsWith("--")),
    ...args.slice(end + 1),
  ];
  const [name, ...rest] = words;
  if (name === undefined && flags.includes("--version")) return { text: `${version()}\n` };
  if (name === undefined || name === "help" || name === "-h" || flags.includes("--help")) {
    return { text: HELP };
  }
  const parsed: Flags = { dryRun: false };
  for (const flag of flags) {
    const base = flag.startsWith("--base=") ? flag.slice("--base=".length) : "";
    if (name === "merge" && flag === "--dry-run") parsed.dryRun = true;
    else if (name === "merge" && base !== "") parsed.base = base;
    else throw new Usage(`\`starlingdb ${name}\` takes no ${flag}`);
  }
  const command = Object.hasOwn(COMMANDS, name) ? COMMANDS[name] : undefined;
  if (!command) throw new Usage(`there is no command \`${name}\``);
  if (!command.arities.includes(rest.length)) throw usage(name, command.shape);
  return command.run(rest, parsed);
}

function version(): string {
  const manifest = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));
  return manifest.version as string;
}

/** Every file that the command opened. Each is closed when the command ends, which frees its lock. */
const opened: Db[] = [];

/** Opens the file at `path` as `device`. With `create: false`, a missing file is refused instead of made. */
function openFile(path: string, device: string, create = true): Db {
  const db = new Db(diskFile(path, { create }), device);
  opened.push(db);
  return db;
}

/** Closes every file the command opened. It throws the first error, once it has closed the rest. */
function closeAll() {
  let failure: unknown;
  for (const db of opened.splice(0).reverse()) {
    try {
      db.close();
    } catch (error) {
      failure ??= error;
    }
  }
  if (failure !== undefined) throw failure;
}

/** Opens a file that must already exist. Opening a missing file would create it, and a mistyped path would then read as an empty database. */
function open(path: string): Db {
  try {
    return openFile(path, READER, false);
  } catch (problem) {
    const code = (problem as { code?: string }).code;
    if (code === "not-found" || code === "invalid")
      throw new Error(`there is no database file at ${path}`);
    throw problem;
  }
}

function realPath(path: string): string | undefined {
  try {
    return realpathSync(path);
  } catch {
    return undefined;
  }
}

function openBoth(path: string, other: string): [Db, Db] {
  const real = realPath(path);
  if (real !== undefined && real === realPath(other)) {
    throw new Error(`${path} and ${other} are the same file`);
  }
  return [open(path), open(other)];
}

function parseJson(text: string, what: string): Json {
  try {
    return JSON.parse(text) as Json;
  } catch (problem) {
    throw new Error(`${what} must be JSON: ${(problem as Error).message}`);
  }
}

function root(db: Db): Json {
  return db.root() ?? null;
}

function describe(path: string): Json {
  const SAMPLES = 3;
  const db = open(path);
  const collections = db.collections().map((name) => {
    const found = db.query(name);
    // For each field, this counts the records that hold it and collects the types of value it holds.
    const fields = new Map<string, { records: number; types: Set<string> }>();
    for (const record of found) {
      for (const [field, value] of Object.entries(record.values)) {
        const entry = fields.get(field) ?? { records: 0, types: new Set<string>() };
        entry.records += 1;
        entry.types.add(typeName(value));
        fields.set(field, entry);
      }
    }
    const described: JsonObject = {};
    for (const field of [...fields.keys()].sort(byBytes)) {
      const { records, types } = fields.get(field)!;
      described[field] = { records, types: [...types].sort(byBytes) };
    }
    return {
      name,
      records: found.length,
      deleted: db.deletedCount(name),
      fields: described,
      sample: found.slice(0, SAMPLES).map(({ id, values }) => ({ id, values })),
    };
  });
  return { file: path, sizeBytes: db.sizeBytes(), root: root(db), collections };
}

function typeName(value: Json): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return "array";
  return typeof value;
}

/** Sorts strings by their UTF-8 bytes, as the database orders its keys. JavaScript's own sort compares UTF-16 units. */
function byBytes(a: string, b: string): number {
  return Buffer.compare(Buffer.from(a), Buffer.from(b));
}

function get(path: string, collection: string, id: string): Json {
  return open(path).state(collection, id) as Json;
}

function query(path: string, collection: string, options: string | undefined): Json {
  const parsed =
    options === undefined ? undefined : (parseJson(options, "a query") as Query<Untyped[string]>);
  return open(path).query(collection, parsed) as Json;
}

function write(path: string, text: string): Json {
  const parsed = parseJson(text, "the writes");
  if (parsed === null || typeof parsed !== "object") {
    throw new Error("the writes must be a JSON array of writes, or one write");
  }
  const writes = (Array.isArray(parsed) ? parsed : [parsed]) as Write[];
  const created = !existsSync(path);
  // A name that no other run has used. So however a file is copied, two different writes never get the same stamp.
  const device = `cli-${randomBytes(8).toString("hex")}`;
  const db = openFile(path, device);
  // One transaction, so that the writes happen all or none, in one commit.
  db.transaction((tx) => writes.forEach((one) => apply(tx, one)));
  return { written: writes.length, root: root(db), device, created };
}

/** Makes one write in `tx`. */
function apply(tx: Tx<Untyped>, write: Write) {
  const { op, collection, id } = write ?? {};
  if (typeof collection !== "string" || typeof id !== "string") {
    throw Object.assign(
      new Error(`a write needs a string \`collection\` and \`id\`: ${JSON.stringify(write)}`),
      { code: "invalid" },
    );
  }
  const values = (write as { values?: Untyped[string] }).values as Untyped[string];
  if (op === "insert") tx.insert(collection, id, values);
  else if (op === "update") tx.update(collection, id, values);
  else if (op === "delete") tx.delete(collection, id);
  else {
    throw Object.assign(
      new Error(`unknown write op ${JSON.stringify(op)}; it is insert, update or delete`),
      { code: "invalid" },
    );
  }
}

function diff(path: string, other: string): Json {
  const [db, otherDb] = openBoth(path, other);
  const found = db.diff(otherDb).map(difference);
  return { sameRecords: found.length === 0, differences: found };
}

function merge(
  path: string,
  otherPath: string,
  basePath: string | undefined,
  dryRun: boolean,
): Json {
  const [db, other] = openBoth(path, otherPath);
  // The base is read into memory and never opened, because opening a file can write to it. Also, git's `%O` is an
  // empty file when two branches added the same file.
  const base = basePath === undefined ? undefined : readDb(basePath);
  if (basePath !== undefined && !base) throw new Error(`there is no database file at ${basePath}`);
  // Listed before the merge, which changes this file. Without a base, the merge cannot tell an edit from a value that
  // is only older.
  const conflicts = base ? db.conflicts(other, base) : null;
  // A dry run merges into a copy of this file held in memory. So it runs the real merge, and shows only the records the merge would change.
  const merged = dryRun ? new Db(memoryFile(db.toBytes()), READER) : db;
  const changed = (merged as Engine).mergeFrom(other).map(difference);
  if (dryRun) return { changed, conflicts, dryRun: true };
  // `sameRecords` is false when this file holds records that the other lacks. To make the two the same, merge the other way.
  return { changed, conflicts, root: root(db), sameRecords: db.root() === other.root() };
}

/** Reads the database a file holds into memory, and never opens it. `undefined` if there is no file. */
function readDb(path: string): Db | undefined {
  let bytes: Uint8Array;
  try {
    bytes = readFileSync(path);
  } catch (problem) {
    if ((problem as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw new Error(`${path}: ${(problem as Error).message}`);
  }
  return new Db(memoryFile(bytes), READER);
}

function verify(path: string): Json {
  const db = open(path);
  db.verify();
  return { ok: true, root: root(db), sizeBytes: db.sizeBytes() };
}

function dump(path: string): Json[] {
  // Keys run by collection, then ID. But `a.b/x` sorts before `a/x`, so put the collections in order.
  const byCollection = new Map<string, Json[]>();
  for (const { collection, id, record } of (open(path) as Engine).changes()) {
    const fields = recordFields(record);
    const line: Json = fields
      ? {
          collection,
          id,
          values: Object.fromEntries(fields.map(({ name, json }) => [name, JSON.parse(json)])),
          stamps: Object.fromEntries(fields.map(({ name, stamp }) => [name, stamp])),
        }
      : { collection, id, deleted: true };
    byCollection.set(collection, [...(byCollection.get(collection) ?? []), line]);
  }
  return [...byCollection.keys()].sort(byBytes).flatMap((name) => byCollection.get(name)!);
}

/** One record of a diff or a merge, with the fields whose values differ. */
function difference({ collection, id, before, after }: RecordDiff): Json {
  return { collection, id, ...recordDiff(before, after) };
}

function print(output: Output) {
  let text: string;
  if ("text" in output) text = output.text;
  else if ("lines" in output)
    text = output.lines.map((line) => `${JSON.stringify(line)}\n`).join("");
  else text = `${JSON.stringify(output.value, null, process.stdout.isTTY ? 2 : undefined)}\n`;
  process.stdout.write(text);
}

// The reader went away, as `head` does. Nothing is wrong with the command.
process.stdout.on("error", (error: NodeJS.ErrnoException) => {
  if (error.code === "EPIPE") process.exit(0);
  console.error(`starlingdb: ${error.message}`);
  process.exit(1);
});

let output: Output | undefined;
let failure: unknown;
try {
  output = run(process.argv.slice(2));
} catch (problem) {
  failure = problem;
}
try {
  closeAll();
} catch (problem) {
  failure ??= problem;
}
if (failure === undefined) {
  print(output!);
} else {
  const message = failure instanceof Error ? failure.message : String(failure);
  if (failure instanceof Usage) {
    console.error(`starlingdb: ${message}\nRun \`starlingdb help\` to see the commands.`);
    process.exitCode = 2;
  } else {
    console.error(`starlingdb: ${message}`);
    process.exitCode = 1;
  }
}
