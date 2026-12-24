// Tests a server's copy in a Cloudflare Durable Object, on the Workers runtime that Miniflare runs
// locally. It covers the file that `durableFile` keeps in the object's storage, and devices
// syncing with the copy in that file.
import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Miniflare } from "miniflare";
import { memory, open, sync } from "@starlingdb/core";
// Sets up the wasm from its file, for the devices in this test. `open` would fetch it, and
// Node cannot fetch from disk.
import "@starlingdb/core/node";

const here = dirname(fileURLToPath(import.meta.url));
const storage = mkdtempSync(join(tmpdir(), "starling-objects-"));

function start() {
  return new Miniflare({
    modules: true,
    // tests/worker.js, as bundled by wrangler.
    modulesRoot: join(here, ".wrangler/test"),
    scriptPath: join(here, ".wrangler/test/worker.js"),
    modulesRules: [
      { type: "ESModule", include: ["**/*.js"] },
      { type: "CompiledWasm", include: ["**/*.wasm"] },
    ],
    compatibilityDate: "2025-01-01",
    durableObjects: {
      COPY: { className: "Copy", useSQLite: true },
      SHARED: { className: "Shared", useSQLite: true },
    },
    durableObjectsPersist: storage,
  });
}

let worker = start();

async function call(name, method, ...parameters) {
  const response = await worker.dispatchFetch(`http://worker/${name}/${method}`, {
    method: "POST",
    body: JSON.stringify(parameters),
  });
  if (!response.ok) throw new Error(await response.text());
  return response.json();
}

try {
  // A file made with the default layout, reaching across several pages. Each page is a row of 16 KiB.
  const made = await call("file", "checkFile", 600, 100_000);
  assert.equal(made.longest, 16 * 1024);
  assert.ok(made.pages > 1);
  // Files as versions with other page sizes would have left them. They must be read and written as they are.
  for (const pageBytes of [1, 7, 64]) {
    assert.ok(
      (await call(`file-${pageBytes}`, "checkFile", 1500, 300, pageBytes)).longest <= pageBytes,
    );
  }
  console.log("a durable file reads back what a file would: passed");

  const exchange = (request) => call("user-1", "sync", request);
  const laptop = await open("laptop", { device: "laptop", adapter: memory() });
  const phone = await open("phone", { device: "phone", adapter: memory() });
  await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
  await phone.use((db) => db.insert("todos", "b", { title: "Call home", done: false }));
  await sync(laptop, exchange);
  const arrived = [];
  const onChange = (changed) => arrived.push(...changed);
  assert.deepEqual(await sync(phone, exchange, { onChange }), { same: true });
  assert.deepEqual(arrived, [{ collection: "todos", id: "a" }]);
  await sync(laptop, exchange);

  // While apart, each device writes a different field of the record. Both changes are kept.
  await laptop.use((db) => db.update("todos", "a", { title: "Buy oat milk" }));
  await phone.use((db) => db.update("todos", "a", { done: true }));
  await sync(laptop, exchange);
  await sync(phone, exchange);
  await sync(laptop, exchange);
  assert.deepEqual(await laptop.use((db) => db.get("todos", "a")), {
    title: "Buy oat milk",
    done: true,
  });
  assert.equal(await laptop.use((db) => db.root()), await phone.use((db) => db.root()));

  // Write enough records to fill many pages of the object's file, then delete half of them.
  await laptop.use((db) =>
    db.transaction((tx) => {
      for (let n = 0; n < 1000; n++)
        tx.insert("todos", `bulk-${n}`, { title: `Todo ${n} ${"x".repeat(n % 700)}`, done: false });
    }),
  );
  await sync(laptop, exchange);
  await laptop.use((db) =>
    db.transaction((tx) => {
      for (let n = 0; n < 1000; n += 2) tx.delete("todos", `bulk-${n}`);
    }),
  );
  await sync(laptop, exchange);
  await sync(phone, exchange);
  const root = await phone.use((db) => db.root());
  assert.equal(await phone.use((db) => db.count("todos")), 502);
  assert.deepEqual(await call("user-1", "inspect"), { root, count: 502 });
  // Another user's object holds another database.
  assert.deepEqual(await call("user-2", "inspect"), { count: 0 });
  console.log("devices sync through a Durable Object: passed");

  // `SyncedObject`. A device syncs by POSTing to it, and hears of changes on a socket.
  const device = "http://worker/shared/device";
  const post = async (request) => {
    const response = await worker.dispatchFetch(device, {
      method: "POST",
      body: JSON.stringify(request),
    });
    if (!response.ok)
      throw Object.assign(new Error(await response.text()), { status: response.status });
    return response.json();
  };
  // A real socket, as a browser opens one, to the address the runtime listens on.
  const live = new URL("/shared/device", await worker.ready);
  live.protocol = "ws:";
  const webSocket = new WebSocket(live);
  const heard = [];
  webSocket.addEventListener("message", (event) => heard.push(event.data));
  await new Promise((resolve) => webSocket.addEventListener("open", resolve));
  const settle = () => new Promise((resolve) => setTimeout(resolve, 100));

  const tablet = await open("tablet", { device: "tablet", adapter: memory() });
  await sync(tablet, post); // Nothing new yet. The copy doesn't change, so no one is told.
  await settle();
  assert.deepEqual(heard, []);
  await tablet.use((db) => db.insert("todos", "t", { title: "From the tablet" }));
  await sync(tablet, post);
  await call("shared", "add", "s", "From the server"); // The app's own method, which calls `changed`.
  await settle();
  assert.deepEqual(heard, ["changed", "changed"]);
  await sync(tablet, post);
  assert.deepEqual(await tablet.use((db) => db.get("todos", "s")), { title: "From the server" });

  // After destroy, what the object held is deleted and a sync is answered 410. Sockets are closed
  // with 4410: both the one that was open and one opened afterwards. Node's socket waits some
  // seconds for the connection to drop before it reports the close.
  const closeCode = (socket) =>
    new Promise((resolve) => socket.addEventListener("close", (event) => resolve(event.code)));
  const hungUp = closeCode(webSocket);
  await call("shared", "destroy");
  assert.equal(await call("shared", "isDestroyed"), true);
  assert.equal(await sync(tablet, post).catch((error) => error.status), 410);
  assert.deepEqual(await Promise.all([hungUp, closeCode(new WebSocket(live))]), [4410, 4410]);
  console.log("a SyncedObject syncs, tells its sockets, and is destroyed: passed");

  // Stop and start the runtime. The object opens the file that its storage kept.
  await worker.dispose();
  worker = start();
  assert.deepEqual(await call("user-1", "inspect"), { root, count: 502 });
  await phone.use((db) => db.update("todos", "b", { done: true }));
  await sync(phone, exchange);
  assert.equal((await call("user-1", "inspect")).root, await phone.use((db) => db.root()));
  console.log("the copy is there when the object starts again: passed");
} finally {
  await worker.dispose();
}
