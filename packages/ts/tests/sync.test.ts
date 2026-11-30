// The sync between a device and a server's copy, run on the built package:
// `bun run --filter starlingdb build`, then `bun run --filter starlingdb test`.
//
// tests/cloudflare.js runs a server's copy in a Durable Object.
import { expect, test } from "bun:test";
import { answerSync, memoryFile, openInMemory } from "../dist/index.js";
import type { SyncReply, SyncRequest } from "../dist/index.js";
import init, { Db } from "../dist/starlingdb.js";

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

test("two devices sync through a server's copy", async () => {
  const { db, requests, replies, exchange } = server();
  const [laptop, phone] = [await openInMemory<Schema>("laptop"), await openInMemory<Schema>("phone")];
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  await phone.insert("todos", "b", { title: "Call home", done: false });

  expect(await laptop.sync(exchange)).toEqual([]);
  expect(await phone.sync(exchange)).toEqual([{ collection: "todos", id: "a" }]);
  expect(await laptop.sync(exchange)).toEqual([{ collection: "todos", id: "b" }]);
  expect(await laptop.root()).toBe(db.root());
  expect(await phone.root()).toBe(db.root());

  // Each field goes to the other device, and neither is sent back what it sent.
  await laptop.update("todos", "a", { title: "Buy oat milk" });
  await phone.update("todos", "a", { done: true });
  requests.length = replies.length = 0;
  await laptop.sync(exchange);
  await phone.sync(exchange);
  await laptop.sync(exchange);
  expect(await laptop.get("todos", "a")).toEqual({ title: "Buy oat milk", done: true });
  expect(await phone.get("todos", "a")).toEqual({ title: "Buy oat milk", done: true });
  expect(requests.map((request) => [request.device, request.changes.length, request.resend])).toEqual([
    ["laptop", 1, false],
    ["phone", 1, false],
    ["laptop", 0, false],
  ]);
  expect(replies.map((reply) => reply.changes.length)).toEqual([0, 1, 1]);

  // With nothing new, nothing is sent either way.
  requests.length = replies.length = 0;
  await phone.sync(exchange);
  expect(requests.map((request) => request.changes.length)).toEqual([0]);
  expect(replies.map((reply) => reply.changes.length)).toEqual([0]);
});

test("an answer that never arrives is made up for by sending everything", async () => {
  const { db, requests, state, exchange } = server();
  const [laptop, phone] = [await openInMemory<Schema>("laptop"), await openInMemory<Schema>("phone")];
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  await laptop.sync(exchange);
  await phone.sync(exchange);

  await laptop.insert("todos", "b", { title: "Call home", done: false });
  await laptop.sync(exchange);
  await phone.insert("todos", "c", { title: "Water plants", done: false });
  // The server merges the phone's record and bookmarks it as holding "b", which it never gets.
  state.lose = true;
  await expect(phone.sync(exchange)).rejects.toThrow("the answer was lost");
  expect(await phone.get("todos", "b")).toBeUndefined();

  requests.length = 0;
  expect(await phone.sync(exchange)).toEqual([{ collection: "todos", id: "b" }]);
  expect(requests.map((request) => request.resend)).toEqual([false, true]);
  expect(await phone.root()).toBe(db.root());

  // And the bookmarks are good again: the next sync sends only what is new.
  await phone.update("todos", "c", { done: true });
  requests.length = 0;
  await phone.sync(exchange);
  expect(requests.map((request) => [request.changes.length, request.resend])).toEqual([[1, false]]);
  await laptop.sync(exchange);
  expect(await laptop.root()).toBe(await phone.root());
});

test("a record written while a request is out goes with the next one", async () => {
  const { db, requests, state, exchange } = server();
  const laptop = await openInMemory<Schema>("laptop");
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });

  state.beforeReply = async () => {
    state.beforeReply = async () => {};
    await laptop.insert("todos", "b", { title: "Call home", done: false });
  };
  await laptop.sync(exchange);
  // The second round sent "a" again, because its bookmark had not moved, and "b". It never sent every record.
  expect(requests.map((request) => [request.changes.length, request.resend])).toEqual([
    [1, false],
    [2, false],
  ]);
  expect(await laptop.root()).toBe(db.root());
  expect(db.count("todos")).toBe(2);
});

test("a device that is always being written to stops asking, and loses nothing", async () => {
  const { db, requests, state, exchange } = server();
  const laptop = await openInMemory<Schema>("laptop");
  let written = 0;
  state.beforeReply = async () => {
    await laptop.insert("todos", `t${written++}`, { title: "More", done: false });
  };
  await laptop.sync(exchange);
  expect(requests.length).toBe(4);
  expect(requests.every((request) => !request.resend)).toBe(true);

  state.beforeReply = async () => {};
  await laptop.sync(exchange);
  expect(await laptop.root()).toBe(db.root());
  expect(db.count("todos")).toBe(4);
});

test("a request that names no device changes nothing", async () => {
  const { db } = server();
  const laptop = await openInMemory<Schema>("laptop");
  await laptop.insert("todos", "a", { title: "Buy milk", done: false });
  const changes = await laptop.changesSinceBookmark("server");
  expect(() => answerSync(db, { device: "", changes, resend: false })).toThrow("must name its device");
  expect(db.root()).toBeUndefined();
  expect(db.bookmarks()).toEqual([]);
});
