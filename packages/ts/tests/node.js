// Tests the package under Node. The other tests do not run on Node.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import { memoryFile, sync } from "@byearlybird/starling-db";
import { open, openFile } from "@byearlybird/starling-db/node";

const newPath = () => join(mkdtempSync(join(tmpdir(), "starling-")), "user.starling");
const opener = fileURLToPath(new URL("./disk-opener.js", import.meta.url));

// Two copies on disk sync, and they are still there when opened again.
const path = newPath();
const server = open(path, { device: "server" });
const laptop = open(newPath(), { device: "laptop" });
laptop.insert("todos", "a", { title: "Buy milk", done: false });
server.insert("todos", "b", { title: "Call home", done: true });
await sync(laptop, async (request) => server.answerSync(request));
assert.equal(laptop.root(), server.root());
assert.equal(laptop.count("todos"), 2);

// A thread of this process is refused the file while this thread has it.
const fromThread = await new Promise((told, failed) => {
  const worker = new Worker(opener, { workerData: [path, Date.now(), 0] });
  worker.once("message", told).once("error", failed);
});
assert.equal(fromThread, "refused");
server.close();

const again = open(path, { device: "server" });
again.verify();
assert.equal(again.root(), laptop.root());
again.close();

// A copy in a file of one's own syncs too.
const inOwnFile = openFile(memoryFile(), { device: "tablet" });
await sync(inOwnFile, async (request) => laptop.answerSync(request));
assert.equal(inOwnFile.root(), laptop.root());
inOwnFile.close();
laptop.close();

// Many processes open one file at the same instant. Exactly one gets it, whether or not a process
// that is gone left a lock there.
for (const leftOver of [false, true]) {
  for (let trial = 0; trial < 3; trial++) {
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
    open(raced).close(); // The process that got the file also let go of it.
  }
}
console.log(`node ${process.version}: passed`);
