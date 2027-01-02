import { expect, test } from "bun:test";
import { openMemory, sync } from "@byearlybird/starling-db";
import type { Changed, Db, Exchange, SyncReply, SyncRequest, Tx } from "@byearlybird/starling-db";

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

const inMemory = (device: string) => openMemory<Schema>({ device });

/** A server's copy. Each request and reply is copied, as it would be on its way there and back. */
async function server() {
  const db = await inMemory("server");
  async function exchange(request: SyncRequest): Promise<SyncReply> {
    return structuredClone(db.answerSync(structuredClone(request)));
  }
  return { db, exchange };
}

const todos = (count: number) => (tx: Tx<Schema>) => {
  for (let i = 0; i < count; i++) {
    tx.insert("todos", `t${String(i).padStart(4, "0")}`, { title: `Todo ${i}`, done: false });
  }
};

async function syncAll(db: Db<Schema>, exchange: Exchange) {
  const changed: Changed[] = [];
  const synced = await sync(db, exchange, { onChange: (records) => changed.push(...records) });
  return { changed, ...synced };
}

test("two devices sync through a server's copy", async () => {
  const { db, exchange } = await server();
  const [laptop, phone] = [await inMemory("laptop"), await inMemory("phone")];
  laptop.insert("todos", "a", { title: "Buy milk", done: false });
  phone.insert("todos", "b", { title: "Call home", done: false });

  expect(await syncAll(laptop, exchange)).toEqual({ changed: [], same: true });
  expect(await syncAll(phone, exchange)).toEqual({
    changed: [{ collection: "todos", id: "a" }],
    same: true,
  });
  expect(await syncAll(laptop, exchange)).toEqual({
    changed: [{ collection: "todos", id: "b" }],
    same: true,
  });
  expect(laptop.root()).toBe(db.root());
  expect(phone.root()).toBe(db.root());

  laptop.update("todos", "a", { title: "Buy oat milk" });
  phone.update("todos", "a", { done: true });
  await sync(laptop, exchange);
  await sync(phone, exchange);
  await sync(laptop, exchange);
  expect(laptop.get("todos", "a")).toEqual({ title: "Buy oat milk", done: true });
  expect(phone.get("todos", "a")).toEqual({ title: "Buy oat milk", done: true });
});

test("a database whose steps are promises syncs too", async () => {
  const { db, exchange } = await server();
  db.transaction(todos(3));
  const phone = await inMemory("phone");
  // As a wrapper does that opens the file anew for each step.
  const later: Parameters<typeof sync>[0] = {
    startSync: async () => phone.startSync(),
    syncStep: async (syncer, reply) => phone.syncStep(syncer, reply),
  };
  expect(await sync(later, exchange)).toEqual({ same: true });
  expect(phone.root()).toBe(db.root());
});

test("a record written while a request is out goes with the same call", async () => {
  const { db, exchange } = await server();
  const laptop = await inMemory("laptop");
  laptop.transaction(todos(500));
  await sync(laptop, exchange);
  db.update("todos", "t0100", { done: true });

  let hasWritten = false;
  const writesBeforeFirstReply: Exchange = async (request) => {
    const reply = await exchange(request);
    if (!hasWritten) laptop.insert("todos", "b", { title: "Call home", done: false });
    hasWritten = true;
    return reply;
  };
  // The write lands between the steps of the comparison. The roots differ at the end, so the
  // sync compares again.
  expect(await syncAll(laptop, writesBeforeFirstReply)).toEqual({
    changed: [{ collection: "todos", id: "t0100" }],
    same: true,
  });
  expect(laptop.root()).toBe(db.root());
  expect(db.count("todos")).toBe(501);
});

test("onChange hears of what arrived before a sync failed", async () => {
  const { db, exchange } = await server();
  db.transaction(todos(20_000));
  const phone = await inMemory("phone");
  const lists: Changed[][] = [];
  const failsOnceSomeArrived: Exchange = (request) =>
    lists.length === 2 ? Promise.reject(new Error("offline")) : exchange(request);
  await expect(
    sync(phone, failsOnceSomeArrived, { onChange: (changed) => lists.push(changed) }),
  ).rejects.toThrow("offline");
  expect(lists.length).toBe(2);
  expect(lists.flat().length).toBe(phone.count("todos"));
});

test("an error that onChange throws ends the sync, and leaves what arrived", async () => {
  const { db, exchange } = await server();
  db.insert("todos", "a", { title: "Buy milk", done: false });
  const laptop = await inMemory("laptop");
  const mine = new Error("mine");
  const onChange = () => {
    throw mine;
  };
  await expect(sync(laptop, exchange, { onChange })).rejects.toBe(mine);
  expect(laptop.get("todos", "a")).toMatchObject({ title: "Buy milk" });
  expect(await sync(laptop, exchange)).toEqual({ same: true });
});

test("an error that the exchange throws reaches the caller as it is", async () => {
  const offline = new Error("offline");
  const laptop = await inMemory("laptop");
  await expect(sync(laptop, () => Promise.reject(offline))).rejects.toBe(offline);
});
