// Tests the package under Node. The other tests do not run on Node.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import { sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/node";

const newPath = () => join(mkdtempSync(join(tmpdir(), "starling-")), "user.starling");
const opener = fileURLToPath(new URL("./disk-opener.js", import.meta.url));

test("two copies on disk sync, and are still there when opened again", async () => {
  const path = newPath();
  const server = open(path, { device: "server" });
  const laptop = open(newPath(), { device: "laptop" });
  laptop.insert("todos", "a", { title: "Buy milk", done: false });
  server.insert("todos", "b", { title: "Call home", done: true });
  await sync(laptop, async (request) => server.answerSync(request));
  assert.equal(laptop.root(), server.root());
  assert.equal(laptop.count("todos"), 2);
  server.close();

  const again = open(path, { device: "server" });
  again.verify();
  assert.equal(again.root(), laptop.root());
  again.close();
  laptop.close();
});

test("a thread of this process is refused a file that this thread has open", async () => {
  const path = newPath();
  const db = open(path);
  const fromThread = await new Promise((told, failed) => {
    const worker = new Worker(opener, { workerData: [path, Date.now(), 0] });
    worker.once("message", told).once("error", failed);
  });
  assert.equal(fromThread, "refused");
  db.close();
});

for (const leftOver of [false, true]) {
  const where = leftOver ? ", where a process that is gone left a lock" : "";
  test(`of many processes that open one file at once, exactly one gets it${where}`, async () => {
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
      assert.deepEqual([...said].sort(), [
        "opened",
        "refused",
        "refused",
        "refused",
        "refused",
        "refused",
      ]);
      open(raced).close(); // The process that got the file also let go of it.
    }
  });
}
