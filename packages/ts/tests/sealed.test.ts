import { expect, test } from "vite-plus/test";
import { generateSecret, memoryFile, openInMemory } from "@starlingdb/core";
import type { SyncReply, SyncRequest } from "@starlingdb/core";
import init, { Db } from "@starlingdb/core/wasm";
// What the `secret` option runs on. Apps cannot import it. The tests here that stop between a write
// and its sealing need the two databases of a pair apart.
import { sealed } from "../dist/sealed.js";

await init();

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

function relay() {
  const db = new Db(memoryFile(), "server");
  const exchange = async (request: SyncRequest): Promise<SyncReply> =>
    structuredClone(db.answerSync(structuredClone(request)));
  return { db, exchange };
}

const device = (name: string, secret: Uint8Array) => openInMemory<Schema>({ device: name, secret });

function serverHolds(db: Db, text: string): boolean {
  const file = new TextDecoder("latin1").decode(db.toBytes());
  return file.includes(text) || JSON.stringify(db.changes()).includes(text);
}

test("two devices sync through a server that cannot read their records", async () => {
  const secret = generateSecret();
  const { db: server, exchange } = relay();
  const [laptop, phone] = [await device("laptop", secret), await device("phone", secret)];

  await laptop.insert("todos", "milk", { title: "Buy oat milk", done: false });
  await phone.transaction((tx) =>
    tx.insert("todos", "call", { title: "Call grandma", done: false }),
  );

  await laptop.sync(exchange);
  expect(await phone.sync(exchange)).toEqual({
    changed: [{ collection: "todos", id: "milk" }],
    same: true,
  });
  expect(await laptop.sync(exchange)).toEqual({
    changed: [{ collection: "todos", id: "call" }],
    same: true,
  });
  expect(await phone.get("todos", "milk")).toEqual({ title: "Buy oat milk", done: false });
  expect(await laptop.query("todos")).toHaveLength(2);

  await phone.update("todos", "milk", { done: true });
  await laptop.delete("todos", "call");
  await phone.sync(exchange);
  await laptop.sync(exchange);
  await phone.sync(exchange);
  for (const db of [laptop, phone]) {
    expect(await db.get("todos", "milk")).toEqual({ title: "Buy oat milk", done: true });
    expect(await db.state("todos", "call")).toEqual({ kind: "deleted" });
  }

  for (const secretText of ["oat milk", "grandma", "todos", "title"]) {
    expect(serverHolds(server, secretText)).toBe(false);
  }
  expect(server.collections()).toEqual(["sealed"]);
});

test("two devices that change different fields of one record while apart keep both changes", async () => {
  const secret = generateSecret();
  const { db: server, exchange } = relay();
  const [laptop, phone] = [await device("laptop", secret), await device("phone", secret)];
  await laptop.insert("todos", "milk", { title: "Buy milk", done: false });
  await laptop.sync(exchange);
  await phone.sync(exchange);

  await laptop.update("todos", "milk", { title: "Buy oat milk" });
  await phone.update("todos", "milk", { done: true });
  await laptop.sync(exchange);
  expect(await phone.sync(exchange)).toEqual({
    changed: [{ collection: "todos", id: "milk" }],
    same: true,
  });
  expect(await laptop.sync(exchange)).toEqual({
    changed: [{ collection: "todos", id: "milk" }],
    same: true,
  });
  for (const db of [laptop, phone]) {
    expect(await db.get("todos", "milk")).toEqual({ title: "Buy oat milk", done: true });
    expect(await db.stamps("todos", "milk")).toEqual({
      title: { counter: 2, device: "laptop" },
      done: { counter: 2, device: "phone" },
    });
  }
  // The next sync finds nothing to do, because the same record seals to the same bytes on each device.
  expect(await phone.sync(exchange)).toEqual({ changed: [], same: true });
  for (const secretText of ["oat milk", "todos", "title", "done"]) {
    expect(serverHolds(server, secretText)).toBe(false);
  }
});

test("a device with another secret cannot read what the server holds", async () => {
  const { exchange } = relay();
  const laptop = await device("laptop", generateSecret());
  const stranger = await device("stranger", generateSecret());
  await laptop.insert("todos", "a", { title: "Private", done: false });
  await laptop.sync(exchange);
  await expect(stranger.sync(exchange)).rejects.toThrow();
  expect(await stranger.get("todos", "a")).toBeUndefined();
});

test("a write that committed but was not sealed is sealed when the pair is opened again", async () => {
  const secret = generateSecret();
  const { exchange } = relay();
  const app = await openInMemory<Schema>({ device: "laptop" });
  const mirror = await openInMemory({ device: "laptop" });
  const laptop = await sealed(app, mirror, secret);
  await laptop.insert("todos", "a", { title: "Sealed", done: false });
  await app.insert("todos", "b", { title: "Written behind its back", done: false }); // As if a tab closed before sealing.

  const reopened = await sealed(app, mirror, secret);
  await reopened.sync(exchange);
  const phone = await device("phone", secret);
  await phone.sync(exchange);
  expect((await phone.query("todos")).map((found) => found.id)).toEqual(["a", "b"]);
});

test("a record written on the mirror but not yet opened is opened when the pair is opened again", async () => {
  const secret = generateSecret();
  const { exchange } = relay();
  const laptop = await device("laptop", secret);
  await laptop.insert("todos", "a", { title: "From the laptop", done: false });
  await laptop.sync(exchange);

  const app = await openInMemory<Schema>({ device: "phone" });
  const mirror = await openInMemory({ device: "phone" });
  await mirror.sync(exchange); // As if the tab closed after the sync but before opening what it brought.
  const phone = await sealed(app, mirror, secret);
  expect(await phone.get("todos", "a")).toEqual({ title: "From the laptop", done: false });
});

test("a later version the mirror synced is opened over the app's older one when the pair is opened again", async () => {
  const secret = generateSecret();
  const { exchange } = relay();
  const app = await openInMemory<Schema>({ device: "laptop" });
  const mirror = await openInMemory({ device: "laptop" });
  const laptop = await sealed(app, mirror, secret);
  await laptop.insert("todos", "a", { title: "Draft", done: false });
  await laptop.sync(exchange);

  const phone = await device("phone", secret);
  await phone.sync(exchange);
  await phone.update("todos", "a", { done: true });
  await phone.sync(exchange);

  await mirror.sync(exchange); // As if the tab closed before opening what the sync brought.
  await sealed(app, mirror, secret);
  expect(await app.get("todos", "a")).toEqual({ title: "Draft", done: true });
});

test("a secret that is not 32 bytes is refused", async () => {
  await expect(openInMemory({ device: "laptop", secret: new Uint8Array(16) })).rejects.toThrow(
    "32 bytes",
  );
});

test("a sealed database leaves out the sync steps that would skip the sealing", async () => {
  const laptop = await device("laptop", generateSecret());
  expect("answerSync" in laptop || "askSync" in laptop || "finishSync" in laptop).toBe(false);
});
