// The sync between a device and a server's copy, run on the built package:
// `bun run --filter @starlingdb/core build`, then `bun run --filter @starlingdb/core test`.
//
// tests/cloudflare.js runs a server's copy in a Durable Object.
import { expect, test } from "bun:test";
import { answerSync, memoryFile, openInMemory } from "@starlingdb/core";
import type { SyncReply, SyncRequest } from "@starlingdb/core";
import init, { Db } from "@starlingdb/core/wasm";

await init();

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

/** A server's copy, and what was asked of it. `lose` drops the next answer on its way back. */
function server() {
  const db = new Db<Schema>(memoryFile(), "server");
  const requests: SyncRequest[] = [];
  const replies: SyncReply[] = [];
  const state = { lose: false, beforeReply: async () => {} };
  async function exchange(request: SyncRequest): Promise<SyncReply> {
    requests.push(request);
    const reply = answerSync(db, structuredClone(request));
    if (state.lose) {
      state.lose = false;
      throw new Error("the answer was lost");
    }
    await state.beforeReply();
    replies.push(reply);
    return structuredClone(reply);
  }
  return { db, requests, replies, state, exchange };
}

/** How many records a request carries. */
const sent = (request: SyncRequest) => request.changes?.length ?? 0;
/** How many records an answer brings. */
const received = (reply: SyncReply) => reply.changes?.length ?? 0;
const sum = (counts: number[]) => counts.reduce((a, b) => a + b, 0);

/** `count` todos, as writes. */
const todos = (count: number) =>
  Array.from({ length: count }, (_, i) => ({
    op: "insert" as const,
    collection: "todos" as const,
    id: `t${String(i).padStart(4, "0")}`,
    values: { title: `Todo ${i}`, done: false },
  }));

test("two devices sync through a server's copy", async () => {
  const { db, requests, replies, exchange } = server();
  const [laptop, phone] = [await openInMemory<Schema>("laptop"), await openInMemory<Schema>("phone")];
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  await phone.insert("todos", "b", { title: "Call home", done: false });

  expect(await laptop.sync(exchange)).toEqual({ changed: [], same: true });
  // The laptop named its root, learned the server holds nothing, and sent its record.
  expect(requests).toEqual([
    { root: (await laptop.root())! },
    { changes: [expect.objectContaining({ id: "a" })] },
  ]);
  expect(await phone.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "a" }], same: true });
  expect(await laptop.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "b" }], same: true });
  expect(await laptop.root()).toBe(db.root());
  expect(await phone.root()).toBe(db.root());

  // Both write the record once while apart: the phone's is kept whole, as its name sorts later.
  await laptop.update("todos", "a", { title: "Buy oat milk" });
  await phone.update("todos", "a", { done: true });
  await laptop.sync(exchange);
  await phone.sync(exchange);
  await laptop.sync(exchange);
  expect(await laptop.get("todos", "a")).toEqual({ title: "Buy milk", done: true });
  expect(await phone.get("todos", "a")).toEqual({ title: "Buy milk", done: true });

  // With nothing new, one request settles it, and nothing travels either way.
  requests.length = replies.length = 0;
  await phone.sync(exchange);
  expect(requests).toEqual([{ root: db.root()! }]);
  expect(replies).toEqual([{ root: db.root()! }]);
});

test("a sync moves what differs, within 512 KB a message", async () => {
  const { db, requests, replies, exchange } = server();
  const [laptop, phone] = [await openInMemory<Schema>("laptop"), await openInMemory<Schema>("phone")];
  await laptop.write(todos(9000));
  await laptop.sync(exchange);
  // The phone holds nothing: it takes every record, a page at a time.
  requests.length = replies.length = 0;
  expect((await phone.sync(exchange)).changed.length).toBe(9000);
  expect(requests.length).toBeGreaterThan(1);
  for (const message of [...requests, ...replies]) expect(JSON.stringify(message).length).toBeLessThanOrEqual(512 * 1024);

  // One record changed on each side: both come from the server, and the phone sends back only its own.
  await phone.update("todos", "t0042", { done: true });
  db.update("todos", "t2042", { done: true });
  requests.length = replies.length = 0;
  expect(await phone.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "t2042" }], same: true });
  expect([sum(requests.map(sent)), sum(replies.map(received))]).toEqual([1, 1]);
  expect(await phone.root()).toBe(db.root());
});

test("an answer that never arrives needs no making up for", async () => {
  const { db, requests, replies, state, exchange } = server();
  const [laptop, phone] = [await openInMemory<Schema>("laptop"), await openInMemory<Schema>("phone")];
  await laptop.write(todos(2000));
  await laptop.sync(exchange);
  await phone.sync(exchange);

  await laptop.insert("todos", "b", { title: "Call home", done: false });
  await laptop.sync(exchange);
  await phone.insert("todos", "c", { title: "Water plants", done: false });
  state.lose = true;
  await expect(phone.sync(exchange)).rejects.toThrow("the answer was lost");
  expect(await phone.get("todos", "b")).toBeUndefined();

  // Nothing was remembered, so the next sync is like any other: only what differs travels.
  requests.length = replies.length = 0;
  expect(await phone.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "b" }], same: true });
  expect(sum(requests.map(sent))).toBe(1);
  expect(sum(replies.map(received))).toBe(1);
  expect(await phone.root()).toBe(db.root());
  await laptop.sync(exchange);
  expect(await laptop.root()).toBe(await phone.root());
});

test("a record written while a request is out goes with the same call", async () => {
  const { db, state, exchange } = server();
  const laptop = await openInMemory<Schema>("laptop");
  await laptop.write(todos(500));
  await laptop.sync(exchange);
  db.update("todos", "t0100", { done: true });

  state.beforeReply = async () => {
    state.beforeReply = async () => {};
    await laptop.insert("todos", "b", { title: "Call home", done: false });
  };
  // The write lands between the steps of the comparison; the roots differ at its end, and the
  // sync compares again.
  expect(await laptop.sync(exchange)).toEqual({ changed: [{ collection: "todos", id: "t0100" }], same: true });
  expect(await laptop.root()).toBe(db.root());
  expect(db.count("todos")).toBe(501);
});

test("a device that is always being written to stops asking, and loses nothing", async () => {
  const { db, requests, state, exchange } = server();
  const laptop = await openInMemory<Schema>("laptop");
  let written = 0;
  state.beforeReply = async () => {
    await laptop.insert("todos", `t${written++}`, { title: "More", done: false });
  };
  // Four rounds, then it leaves the rest to the next sync, and says that the copies differ.
  expect((await laptop.sync(exchange)).same).toBe(false);
  expect(requests.length).toBeLessThanOrEqual(8);

  state.beforeReply = async () => {};
  expect((await laptop.sync(exchange)).same).toBe(true);
  expect(await laptop.root()).toBe(db.root());
  expect(db.count("todos")).toBe(written);
});

test("a copy in a page answers, and its steps can be taken one at a time", async () => {
  const [laptop, phone] = [await openInMemory<Schema>("laptop"), await openInMemory<Schema>("phone")];
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  await phone.insert("todos", "b", { title: "Call home", done: false });

  // The phone's root differs, so it answers with its root's summary; the laptop then knows which
  // records differ, and asks for one and sends the other.
  const session = await laptop.askSync();
  const first = session.request();
  expect(first).toEqual({ root: (await laptop.root())! });
  const { changed, next } = await laptop.finishSync(session, await phone.answerSync(first));
  expect(changed).toEqual([]);
  expect(next).toEqual({ keys: ["todos/b"], changes: [expect.objectContaining({ id: "a" })] });
  const last = await laptop.finishSync(session, await phone.answerSync(next as SyncRequest));
  expect(last).toEqual({ changed: [{ collection: "todos", id: "b" }], next: "same" });
  session.free();

  // All of it in one call.
  await phone.insert("todos", "c", { title: "Water plants", done: false });
  expect(await phone.sync((request) => laptop.answerSync(request))).toEqual({ changed: [], same: true });
  expect(await phone.root()).toBe(await laptop.root());
});

test("a request that is not one changes nothing", async () => {
  const { db } = server();
  expect(() => answerSync(db, { nodes: "abc" })).toThrow("`nodes`");
  expect(() => answerSync(db, { changes: [{ collection: "todos", id: "a", record: "nonsense" }] })).toThrow("not a record");
  expect(db.root()).toBeUndefined();
});

test("an answer that is not one is refused, not taken for a copy with no records", async () => {
  const laptop = await openInMemory<Schema>("laptop");
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  // Such as the body of a server's error, passed on without a look at its status.
  const exchange = async () => ({ error: "unauthorized" }) as unknown as SyncReply;
  await expect(laptop.sync(exchange)).rejects.toThrow("`root`");
  // A copy with no records says so.
  expect(answerSync(server().db, {})).toEqual({ root: null });
});

test("an answer that brings nothing asked for ends the sync, where it would have asked again without end", async () => {
  const { db, exchange } = server();
  db.insert("todos", "b", { title: "Call home", done: false });
  const laptop = await openInMemory<Schema>("laptop");
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  const withoutRecords = async (request: SyncRequest) => ({ ...(await exchange(request)), changes: undefined });
  await expect(laptop.sync(withoutRecords)).rejects.toThrow("none of the records asked for");
  expect((await laptop.sync(exchange)).same).toBe(true);
});
