// Tests the package under Node. The other tests do not run on Node.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import { memory, open } from "@starlingdb/core";
import { Db, diskFile } from "@starlingdb/core/node";

const newPath = () => join(mkdtempSync(join(tmpdir(), "starling-")), "user.starling");
const opener = fileURLToPath(new URL("./disk-opener.js", import.meta.url));

// A device syncs with a copy on disk, and the copy is still there when opened again.
const path = newPath();
const server = new Db(diskFile(path), "server");
const laptop = await open("laptop", { device: "laptop", adapter: memory() });
await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
server.insert("todos", "b", { title: "Call home", done: true });
await laptop.sync(async (request) => server.answerSync(request));
assert.equal(await laptop.use((db) => db.root()), server.root());
assert.equal(await laptop.use((db) => db.count("todos")), 2);

// A thread of this process is refused the file while this thread has it.
const fromThread = await new Promise((told, failed) => {
  const worker = new Worker(opener, { workerData: [path, Date.now(), 0] });
  worker.once("message", told).once("error", failed);
});
assert.equal(fromThread, "refused");
server.close();

const again = new Db(diskFile(path), "server");
again.verify();
assert.equal(again.root(), await laptop.use((db) => db.root()));
again.close();

// Many processes open one file at the same instant. Exactly one gets it, whether or not a process
// that is gone left a lock there.
for (const leftOver of [false, true]) {
  for (let trial = 0; trial < 10; trial++) {
    const raced = newPath();
    if (leftOver)
      writeFileSync(
        `${raced}.lock`,
        JSON.stringify({ pid: 2 ** 30, host: hostname(), token: "left-over" }),
      );
    const startAtMs = Date.now() + 400;
    const said = await Promise.all(
      Array.from(
        { length: 6 },
        () =>
          new Promise((told) =>
            execFile(process.execPath, [opener, raced, startAtMs, 300], (_, out, err) =>
              told(out.trim() || err),
            ),
          ),
      ),
    );
    assert.deepEqual(
      [...said].sort(),
      ["opened", "refused", "refused", "refused", "refused", "refused"],
      `left over: ${leftOver}`,
    );
    diskFile(raced).close(); // The process that got the file also let go of it.
  }
}
console.log(`node ${process.version}: passed`);
