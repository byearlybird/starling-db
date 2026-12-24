import { expect, test } from "bun:test";
import { Db, diskFile, memoryFile } from "@starlingdb/core/node";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { hostname, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { checkFile } from "@starlingdb/core/testing";

type Schema = { todos: { title: string; done: boolean } };

const newPath = () => join(mkdtempSync(join(tmpdir(), "starling-")), "user.starling");

test("a file in memory reads back what a file would", () => {
  checkFile(memoryFile(), { steps: 5000, span: 300 });
});

test("a database lives in a file in memory, and another starts from a copy of its bytes", () => {
  const db = new Db<Schema>(memoryFile(), "laptop");
  db.transaction((tx) => {
    for (let n = 0; n < 500; n++)
      tx.insert("todos", `t${n}`, { title: `Todo ${n} ${"x".repeat(n)}`, done: false });
  });
  for (let n = 0; n < 500; n += 3) db.delete("todos", `t${n}`);
  db.verify();
  expect(db.sizeBytes()).toBe(db.toBytes().length);

  // Try plain bytes and a Node `Buffer`, whose `slice` shares its memory. Neither may be written to.
  for (const bytes of [db.toBytes(), Buffer.from(db.toBytes())]) {
    const before = Uint8Array.from(bytes);
    const copy = new Db<Schema>(memoryFile(bytes), "phone");
    copy.verify();
    expect(copy.root()).toBe(db.root());
    expect(copy.count("todos")).toBe(333);
    copy.insert("todos", "new", { title: "Only here", done: false });
    copy.delete("todos", "t1");
    expect(Uint8Array.from(bytes)).toEqual(before);
  }
  expect(db.get("todos", "new")).toBeUndefined();
});

test("a file on disk reads back what a file would", () => {
  const path = newPath();
  const file = diskFile(path);
  const model = checkFile(file, { steps: 3000, span: 5000 });
  file.close();
  expect<Uint8Array>(new Uint8Array(readFileSync(path))).toEqual(model);
});

test("a database lives in a file on disk, which one Db has at a time", () => {
  const path = newPath();
  const db = new Db<Schema>(diskFile(path), "server");
  db.transaction((tx) => {
    for (let n = 0; n < 500; n++)
      tx.insert("todos", `t${n}`, { title: `Todo ${n} ${"x".repeat(n)}`, done: false });
  });
  for (let n = 0; n < 500; n += 3) db.delete("todos", `t${n}`);
  const root = db.root();
  expect(() => diskFile(path)).toThrow(`is open in process ${process.pid}`);
  db.close();
  // Nothing is left beside the file: no lock, and no draft or break file used to make one.
  expect(readdirSync(dirname(path))).toEqual(["user.starling"]);

  const again = new Db<Schema>(diskFile(path), "server");
  again.verify();
  expect(again.root()).toBe(root);
  expect(again.count("todos")).toBe(333);
  expect(again.sizeBytes()).toBe(readFileSync(path).length);
  again.close();
});

test("a file reached by another name meets the same lock", () => {
  const path = newPath();
  const linked = join(mkdtempSync(join(tmpdir(), "starling-")), "linked");
  symlinkSync(dirname(path), linked);
  const file = diskFile(path);
  expect(() => diskFile(join(linked, "user.starling"))).toThrow("is open in process");
  file.close();
  diskFile(join(linked, "user.starling")).close();
});

test("closing a file twice leaves a later open of it alone", () => {
  const path = newPath();
  const first = diskFile(path);
  first.close();
  const second = diskFile(path);
  first.close();
  expect(existsSync(`${path}.lock`)).toBe(true);
  expect(() => diskFile(path)).toThrow("is open in process");
  expect(second.getSize()).toBe(0);
  second.close();
});

test("a lock is kept while its process runs, and taken over once it is gone", () => {
  const path = newPath();
  const lock = (pid: number, host = hostname()) =>
    writeFileSync(`${path}.lock`, JSON.stringify({ pid, host, token: "left-over" }));

  lock(process.ppid);
  expect(() => diskFile(path)).toThrow(`is open in process ${process.ppid}`);
  expect(existsSync(path)).toBe(false);

  // Cases: no such process, no process at all, another machine's process, and not a lock.
  for (const leftOver of [
    () => lock(2 ** 30),
    () => lock(0),
    () => lock(-1),
    () => lock(process.ppid, "another-machine"),
    () => writeFileSync(`${path}.lock`, "{"),
  ]) {
    leftOver();
    const db = new Db<Schema>(diskFile(path), "server");
    db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
    db.close();
  }
  const db = new Db<Schema>(diskFile(path), "server");
  expect(db.count("todos")).toBe(5);
  db.close();
});

test("a file that cannot be opened leaves no lock", () => {
  const missing = join(tmpdir(), `starling-missing-${crypto.randomUUID()}`, "user.starling");
  expect(() => diskFile(missing)).toThrow();
  expect(existsSync(`${missing}.lock`)).toBe(false);
});

test("with create: false, a missing file is refused and not made", () => {
  const path = newPath();
  expect(() => diskFile(path, { create: false })).toThrow(
    expect.objectContaining({ code: "not-found" }),
  );
  expect(readdirSync(dirname(path))).toEqual([]);
  new Db<Schema>(diskFile(path), "server").close();
  diskFile(path, { create: false }).close();
});
