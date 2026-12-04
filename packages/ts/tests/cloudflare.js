// A server's copy in a Cloudflare Durable Object, on the Workers runtime that Miniflare runs
// locally: the file `durableFile` keeps in the object's storage, and devices syncing with the
// copy in it. Run under Node by `bun run --filter starlingdb test`, after a build.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Miniflare } from "miniflare";
import { openInMemory } from "../dist/index.js";
import { initSync } from "../dist/starlingdb.js";

// Loads the wasm from its file: `openInMemory` would fetch it, which Node cannot do from disk.
initSync({ module: readFileSync(new URL("../dist/starlingdb_bg.wasm", import.meta.url)) });

const here = dirname(fileURLToPath(import.meta.url));
const storage = mkdtempSync(join(tmpdir(), "starling-objects-"));

function start() {
  return new Miniflare({
    modules: true,
    modulesRoot: join(here, ".."),
    scriptPath: join(here, "cloudflare-worker.js"),
    modulesRules: [
      { type: "ESModule", include: ["**/*.js"] },
      { type: "CompiledWasm", include: ["**/*.wasm"] },
    ],
    compatibilityDate: "2025-01-01",
    durableObjects: { COPY: { className: "Copy", useSQLite: true } },
    durableObjectsPersist: storage,
  });
}

let worker = start();

/** Calls `method` of the object `name` with `parameters`, and gives what it returned. */
async function call(name, method, ...parameters) {
  const response = await worker.dispatchFetch(`http://worker/${name}/${method}`, { method: "POST", body: JSON.stringify(parameters) });
  if (!response.ok) throw new Error(await response.text());
  return response.json();
}

try {
  // A file as it is made, reaching across several of its pages, each a row of 16 KiB.
  const made = await call("file", "checkFile", 600, 100_000);
  assert.equal(made.longest, 16 * 1024);
  assert.ok(made.pages > 1);
  // Files as versions with other page sizes would have left them: read and written as they are.
  for (const pageBytes of [1, 7, 64]) {
    assert.ok((await call(`file-${pageBytes}`, "checkFile", 1500, 300, pageBytes)).longest <= pageBytes);
  }
  console.log("a durable file reads back what a file would: passed");

  const exchange = (request) => call("user-1", "sync", request);
  const laptop = await openInMemory("laptop");
  const phone = await openInMemory("phone");
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  await phone.insert("todos", "b", { title: "Call home", done: false });
  await laptop.sync(exchange);
  assert.deepEqual(await phone.sync(exchange), { changed: [{ collection: "todos", id: "a" }], same: true });
  await laptop.sync(exchange);

  // Both write the record once while apart: the phone's is kept whole, as its name sorts later.
  await laptop.update("todos", "a", { title: "Buy oat milk" });
  await phone.update("todos", "a", { done: true });
  await laptop.sync(exchange);
  await phone.sync(exchange);
  await laptop.sync(exchange);
  assert.deepEqual(await laptop.get("todos", "a"), { title: "Buy milk", done: true });
  assert.equal(await laptop.root(), await phone.root());

  // Enough records to fill many pages of the object's file, then half of them deleted.
  await laptop.transaction((tx) => {
    for (let n = 0; n < 1000; n++) tx.insert("todos", `bulk-${n}`, { title: `Todo ${n} ${"x".repeat(n % 700)}`, done: false });
  });
  await laptop.sync(exchange);
  await laptop.transaction((tx) => {
    for (let n = 0; n < 1000; n += 2) tx.delete("todos", `bulk-${n}`);
  });
  await laptop.sync(exchange);
  await phone.sync(exchange);
  const root = await phone.root();
  assert.equal(await phone.count("todos"), 502);
  assert.deepEqual(await call("user-1", "inspect"), { root, count: 502 });
  // Another user's object holds another database.
  assert.deepEqual(await call("user-2", "inspect"), { count: 0 });
  console.log("devices sync through a Durable Object: passed");

  // The runtime is stopped and started: the object opens the file its storage kept.
  await worker.dispose();
  worker = start();
  assert.deepEqual(await call("user-1", "inspect"), { root, count: 502 });
  await phone.update("todos", "b", { done: true });
  await phone.sync(exchange);
  assert.equal((await call("user-1", "inspect")).root, await phone.root());
  console.log("the copy is there when the object starts again: passed");
} finally {
  await worker.dispose();
}
