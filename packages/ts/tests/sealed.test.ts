// End-to-end encrypted sync through a server that holds no key, run on the built package.
import { expect, test } from "bun:test";
import { answerSync, generateSecret, memoryFile, openInMemory, sealed } from "@starlingdb/core";
import type { SyncReply, SyncRequest } from "@starlingdb/core";
import init, { Db } from "@starlingdb/core/wasm";

await init();

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

function relay() {
  const db = new Db(memoryFile(), "server");
  const exchange = async (request: SyncRequest): Promise<SyncReply> => structuredClone(answerSync(db, structuredClone(request)));
  return { db, exchange };
}

const device = async (name: string, secret: Uint8Array) =>
  sealed(await openInMemory<Schema>(name), await openInMemory(name), secret);

/** Whether `text` appears anywhere in the server's file or in what it would send. */
function serverHolds(db: Db, text: string): boolean {
  const file = new TextDecoder("latin1").decode(db.toBytes());
  return file.includes(text) || JSON.stringify(db.changes()).includes(text);
}

test("two devices sync through a server that cannot read their records", async () => {
  const secret = generateSecret();
  const { db: server, exchange } = relay();
  const [laptop, phone] = [await device("laptop", secret), await device("phone", secret)];

  await laptop.insert("todos", "milk", { title: "Buy oat milk", done: false });
  await phone.transaction((tx) => tx.insert("todos", "call", { title: "Call grandma", done: false }));

  await laptop.sync(exchange);
  expect(await phone.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "milk" }], same: true });
  expect(await laptop.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "call" }], same: true });
  expect(await phone.get("todos", "milk")).toEqual({ title: "Buy oat milk", done: false });
  expect(await laptop.query("todos")).toHaveLength(2);

  // An update and a deletion travel too, and the later write wins as it does unsealed.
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
  expect(await phone.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "milk" }], same: true });
  expect(await laptop.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "milk" }], same: true });
  for (const db of [laptop, phone]) {
    expect(await db.get("todos", "milk")).toEqual({ title: "Buy oat milk", done: true });
    expect(await db.stamps("todos", "milk")).toEqual({ title: { counter: 2, device: "laptop" }, done: { counter: 2, device: "phone" } });
  }
  // A sync that follows finds nothing to do: the same record seals to the same bytes on each device.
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
  const app = await openInMemory<Schema>("laptop");
  const mirror = await openInMemory("laptop");
  const laptop = await sealed(app, mirror, secret);
  await laptop.insert("todos", "a", { title: "Sealed", done: false });
  await app.insert("todos", "b", { title: "Written behind its back", done: false }); // as if a tab closed before sealing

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

  const app = await openInMemory<Schema>("phone");
  const mirror = await openInMemory("phone");
  await mirror.sync(exchange); // synced, as if the tab closed before opening what came
  const phone = await sealed(app, mirror, secret);
  expect(await phone.get("todos", "a")).toEqual({ title: "From the laptop", done: false });
});

test("a later version the mirror synced is opened over the app's older one when the pair is opened again", async () => {
  const secret = generateSecret();
  const { exchange } = relay();
  const app = await openInMemory<Schema>("laptop");
  const mirror = await openInMemory("laptop");
  const laptop = await sealed(app, mirror, secret);
  await laptop.insert("todos", "a", { title: "Draft", done: false });
  await laptop.sync(exchange);

  const phone = await device("phone", secret);
  await phone.sync(exchange);
  await phone.update("todos", "a", { done: true });
  await phone.sync(exchange);

  await mirror.sync(exchange); // as if the tab closed before opening what came
  await sealed(app, mirror, secret);
  expect(await app.get("todos", "a")).toEqual({ title: "Draft", done: true });
});
