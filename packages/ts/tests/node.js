// The package under Node, which the other tests do not run on: a server's copy in a file on disk
// answering a device, and processes and threads that race to open one file. Run by
// `bun run --filter starlingdb test`, after a build.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import { openInMemory } from "../dist/index.js";
import { Db, answerSync, diskFile } from "../dist/node.js";

const newPath = () => join(mkdtempSync(join(tmpdir(), "starling-")), "user.starling");
const opener = fileURLToPath(new URL("./disk-opener.js", import.meta.url));

// A device syncs with a copy on disk, which is there when opened again.
const path = newPath();
const server = new Db(diskFile(path), "server");
const laptop = await openInMemory("laptop");
await laptop.insert("todos", "a", { title: "Buy milk", done: false });
server.insert("todos", "b", { title: "Call home", done: true });
await laptop.sync(async (request) => answerSync(server, request));
assert.equal(await laptop.root(), server.root());
assert.equal(await laptop.count("todos"), 2);

// A thread of this process is refused the file while this thread has it.
const fromThread = await new Promise((told, failed) => {
  const worker = new Worker(opener, { workerData: [path, Date.now(), 0] });
  worker.once("message", told).once("error", failed);
});
assert.equal(fromThread, "refused");
server.close();

const again = new Db(diskFile(path), "server");
again.verify();
assert.equal(again.root(), await laptop.root());
assert.deepEqual(again.bookmarks(), ["laptop"]);
again.close();

// Many processes open one file at the same instant: one gets it, whether or not a lock was left
// there by a process that is gone.
for (const leftOver of [false, true]) {
  for (let trial = 0; trial < 10; trial++) {
    const raced = newPath();
    if (leftOver) writeFileSync(`${raced}.lock`, JSON.stringify({ pid: 2 ** 30, host: hostname(), token: "left-over" }));
    const startAtMs = Date.now() + 400;
    const said = await Promise.all(
      Array.from({ length: 6 }, () => new Promise((told) => execFile(process.execPath, [opener, raced, startAtMs, 300], (_, out, err) => told(out.trim() || err)))),
    );
    assert.deepEqual([...said].sort(), ["opened", "refused", "refused", "refused", "refused", "refused"], `left over: ${leftOver}`);
    diskFile(raced).close(); // and the one that got it let go of it
  }
}
console.log(`node ${process.version}: passed`);
