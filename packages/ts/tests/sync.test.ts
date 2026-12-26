import { expect, test } from "bun:test";
import { memory, memoryFile, open, sync } from "@starlingdb/core";
import { handleSync, httpExchange } from "@starlingdb/core/http";
import type { Changed, SharedDb, SyncReply, SyncRequest, Tx } from "@starlingdb/core";
import init, { Db } from "@starlingdb/core/wasm";

await init();

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };
type Exchange = (request: SyncRequest) => Promise<SyncReply>;

const inMemory = (device: string) => open<Schema>(device, { device, adapter: memory() });

/** A server's copy, and a record of what was asked of it. `lose` drops the next answer on its way back. */
function server() {
  const db = new Db<Schema>(memoryFile(), "server");
  const requests: SyncRequest[] = [];
  const replies: SyncReply[] = [];
  const state = { lose: false, beforeReply: async () => {} };
  async function exchange(request: SyncRequest): Promise<SyncReply> {
    requests.push(request);
    const reply = db.answerSync(structuredClone(request));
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

const sent = (request: SyncRequest) => request.changes?.length ?? 0;
const received = (reply: SyncReply) => reply.changes?.length ?? 0;
const sum = (counts: number[]) => counts.reduce((a, b) => a + b, 0);

/** Writes `count` todos in one transaction. */
const todos = (count: number) => (tx: Tx<Schema>) => {
  for (let i = 0; i < count; i++) {
    tx.insert("todos", `t${String(i).padStart(4, "0")}`, { title: `Todo ${i}`, done: false });
  }
};

/** Syncs `db`, and returns what `onChange` heard along with what the sync resolved to. */
async function syncAll(db: SharedDb<Schema> | Db<Schema>, exchange: Exchange) {
  const changed: Changed[] = [];
  const synced = await sync(db, exchange, { onChange: (records) => changed.push(...records) });
  return { changed, ...synced };
}

test("two devices sync through a server's copy", async () => {
  const { db, requests, replies, exchange } = server();
  const [laptop, phone] = [await inMemory("laptop"), await inMemory("phone")];
  await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
  await phone.use((db) => db.insert("todos", "b", { title: "Call home", done: false }));

  expect(await syncAll(laptop, exchange)).toEqual({ changed: [], same: true });
  // The laptop sent its root, learned that the server holds nothing, and sent its record.
  expect(requests).toEqual([
    { v: 2, ranges: [["", null, (await laptop.use((db) => db.root()))!]] },
    { v: 2, changes: [expect.objectContaining({ id: "a" })] },
  ]);
  expect(await syncAll(phone, exchange)).toEqual({
    changed: [{ collection: "todos", id: "a" }],
    same: true,
  });
  expect(await syncAll(laptop, exchange)).toEqual({
    changed: [{ collection: "todos", id: "b" }],
    same: true,
  });
  expect(await laptop.use((db) => db.root())).toBe(db.root());
  expect(await phone.use((db) => db.root())).toBe(db.root());

  await laptop.use((db) => db.update("todos", "a", { title: "Buy oat milk" }));
  await phone.use((db) => db.update("todos", "a", { done: true }));
  await sync(laptop, exchange);
  await sync(phone, exchange);
  await sync(laptop, exchange);
  expect(await laptop.use((db) => db.get("todos", "a"))).toEqual({
    title: "Buy oat milk",
    done: true,
  });
  expect(await phone.use((db) => db.get("todos", "a"))).toEqual({
    title: "Buy oat milk",
    done: true,
  });

  requests.length = replies.length = 0;
  await sync(phone, exchange);
  expect(requests).toEqual([{ v: 2, ranges: [["", null, db.root()!]] }]);
  expect(replies).toEqual([{ root: db.root()!, ranges: [null] }]);
});

test("a sync moves what differs, within 512 KB a message", async () => {
  const { db, requests, replies, exchange } = server();
  const [laptop, phone] = [await inMemory("laptop"), await inMemory("phone")];
  await laptop.use((db) => db.transaction(todos(9000)));
  await sync(laptop, exchange);
  // The phone holds nothing, so it takes every record, as many at a time as fit.
  requests.length = replies.length = 0;
  expect((await syncAll(phone, exchange)).changed.length).toBe(9000);
  expect(requests.length).toBeGreaterThan(1);
  for (const message of [...requests, ...replies])
    expect(JSON.stringify(message).length).toBeLessThanOrEqual(512 * 1024);

  // One record changed on each side. The server sends both, and the phone sends back only its own.
  await phone.use((db) => db.update("todos", "t0042", { done: true }));
  db.update("todos", "t2042", { done: true });
  requests.length = replies.length = 0;
  expect(await syncAll(phone, exchange)).toEqual({
    changed: [{ collection: "todos", id: "t2042" }],
    same: true,
  });
  expect([sum(requests.map(sent)), sum(replies.map(received))]).toEqual([1, 1]);
  expect(await phone.use((db) => db.root())).toBe(db.root());
});

test("an answer that never arrives needs no making up for", async () => {
  const { db, requests, replies, state, exchange } = server();
  const [laptop, phone] = [await inMemory("laptop"), await inMemory("phone")];
  await laptop.use((db) => db.transaction(todos(2000)));
  await sync(laptop, exchange);
  await sync(phone, exchange);

  await laptop.use((db) => db.insert("todos", "b", { title: "Call home", done: false }));
  await sync(laptop, exchange);
  await phone.use((db) => db.insert("todos", "c", { title: "Water plants", done: false }));
  state.lose = true;
  await expect(sync(phone, exchange)).rejects.toThrow("the answer was lost");
  expect(await phone.use((db) => db.get("todos", "b"))).toBeUndefined();

  // Nothing was remembered, so the next sync is like any other. Only what differs is sent.
  requests.length = replies.length = 0;
  expect(await syncAll(phone, exchange)).toEqual({
    changed: [{ collection: "todos", id: "b" }],
    same: true,
  });
  expect(sum(requests.map(sent))).toBe(1);
  expect(sum(replies.map(received))).toBe(1);
  expect(await phone.use((db) => db.root())).toBe(db.root());
  await sync(laptop, exchange);
  expect(await laptop.use((db) => db.root())).toBe(await phone.use((db) => db.root()));
});

test("onChange hears of what arrived before a sync failed", async () => {
  const { db, exchange } = server();
  db.transaction(todos(20_000));
  const phone = await inMemory("phone");
  const lists: Changed[][] = [];
  const failsOnceSomeArrived: Exchange = (request) =>
    lists.length === 2 ? Promise.reject(new Error("offline")) : exchange(request);
  await expect(
    sync(phone, failsOnceSomeArrived, { onChange: (changed) => lists.push(changed) }),
  ).rejects.toThrow("offline");
  expect(lists.length).toBe(2);
  expect(lists.flat().length).toBe(await phone.use((db) => db.count("todos")));
});

test("a record written while a request is out goes with the same call", async () => {
  const { db, state, exchange } = server();
  const laptop = await inMemory("laptop");
  await laptop.use((db) => db.transaction(todos(500)));
  await sync(laptop, exchange);
  db.update("todos", "t0100", { done: true });

  state.beforeReply = async () => {
    state.beforeReply = async () => {};
    await laptop.use((db) => db.insert("todos", "b", { title: "Call home", done: false }));
  };
  // The write lands between the steps of the comparison. The roots differ at the end, so the
  // sync compares again.
  expect(await syncAll(laptop, exchange)).toEqual({
    changed: [{ collection: "todos", id: "t0100" }],
    same: true,
  });
  expect(await laptop.use((db) => db.root())).toBe(db.root());
  expect(db.count("todos")).toBe(501);
});

test("a device that is always being written to stops asking, and loses nothing", async () => {
  const { db, requests, state, exchange } = server();
  const laptop = await inMemory("laptop");
  let written = 0;
  state.beforeReply = async () => {
    await laptop.use((db) => db.insert("todos", `t${written++}`, { title: "More", done: false }));
  };
  // After a few comparisons that got no further, the sync leaves the rest to the next sync and reports that the copies differ.
  expect((await sync(laptop, exchange)).same).toBe(false);
  expect(requests.length).toBeLessThanOrEqual(8);

  state.beforeReply = async () => {};
  expect((await sync(laptop, exchange)).same).toBe(true);
  expect(await laptop.use((db) => db.root())).toBe(db.root());
  expect(db.count("todos")).toBe(written);
});

test("a Db syncs too, any copy can answer, and an error in onChange leaves what arrived", async () => {
  const laptop = new Db<Schema>(memoryFile(), "laptop");
  const phone = await inMemory("phone");
  laptop.insert("todos", "a", { title: "Buy milk", done: false });
  await phone.use((db) => db.insert("todos", "b", { title: "Call home", done: false }));
  const answer: Exchange = (request) => phone.use((db) => db.answerSync(request));

  // The phone's root differs, so it answers with a list of its records. From that, the laptop knows
  // which records differ. It asks for one and sends the other.
  const requests: SyncRequest[] = [];
  const synced = await syncAll(laptop, async (request) => {
    requests.push(request);
    return answer(request);
  });
  expect(synced).toEqual({ changed: [{ collection: "todos", id: "b" }], same: true });
  expect(requests).toEqual([
    { v: 2, ranges: [["", null, expect.any(String)]] },
    {
      v: 2,
      want: [["todos/b"]],
      changes: [expect.objectContaining({ id: "a" })],
    },
  ]);

  await phone.use((db) => db.insert("todos", "c", { title: "Read", done: false }));
  const mine = new Error("mine");
  const onChange = () => {
    throw mine;
  };
  await expect(sync(laptop, answer, { onChange })).rejects.toBe(mine);
  expect(laptop.get("todos", "c")).toMatchObject({ title: "Read" });
  expect(await sync(laptop, answer)).toEqual({ same: true });
});

test("a request that is not one changes nothing", async () => {
  const { db } = server();
  expect(() => db.answerSync({ v: 2, ranges: "abc" as any })).toThrow("`ranges`");
  expect(() =>
    db.answerSync({ v: 2, changes: [{ collection: "todos", id: "a", record: "nonsense" }] }),
  ).toThrow("not a record");
  expect(db.root()).toBeUndefined();
});

test("an error says what kind it is in its code", async () => {
  const { db } = server();
  db.insert("todos", "a", { title: "Buy milk", done: false });
  expect(() => db.insert("todos", "a", { title: "Again", done: false })).toThrow(
    expect.objectContaining({ code: "exists", message: "todos/a already exists" }),
  );
  expect(() => new Db(memoryFile(new TextEncoder().encode("not a database")), "server")).toThrow(
    expect.objectContaining({ code: "damaged" }),
  );
  // A transaction's function gets the same errors, and its own error comes back as it threw it.
  const mine = new Error("mine");
  expect(() =>
    db.transaction((tx) => {
      expect(() => tx.update("todos", "none", {})).toThrow(
        expect.objectContaining({ code: "not-found" }),
      );
      throw mine;
    }),
  ).toThrow(mine);
  // The database behind `open` rejects with them too.
  const phone = await inMemory("phone");
  await expect(phone.use((db) => db.update("todos", "none", {}))).rejects.toMatchObject({
    code: "not-found",
  });
  await expect(phone.use((db) => db.query("todos", { limit: 0 }))).rejects.toMatchObject({
    code: "invalid",
  });
});

test("a copy that is given no device name writes under a random one of its own", async () => {
  const adapter = memory();
  const written = async (id: string) => {
    const shared = await open<Schema>("todos", { adapter });
    const device = await shared.use((db) => {
      db.insert("todos", id, { title: "Buy milk", done: false });
      return db.stamps("todos", id)!.title!.device;
    });
    await shared.close();
    return device;
  };
  const server = new Db<Schema>(memoryFile());
  server.insert("todos", "c", { title: "Ship", done: false });
  const devices = [
    await written("a"),
    await written("b"), // the same file, opened again
    server.stamps("todos", "c")!.title!.device,
  ];
  for (const device of devices) expect(device).toMatch(/^[0-9a-f]{12}$/);
  expect(new Set(devices).size).toBe(3);
});

test("every error StarlingDB throws has a code", async () => {
  await expect(open("app.starling", { device: "", adapter: memory() })).rejects.toMatchObject({
    code: "invalid",
  });
  const phone = await inMemory("phone");
  await phone.close();
  await expect(phone.use((db) => db.get("todos", "a"))).rejects.toMatchObject({ code: "closed" });
  // `open` needs a dedicated worker's file storage, which Node has not.
  await expect(open("app.starling", { device: "laptop" })).rejects.toMatchObject({
    code: "invalid",
    message: expect.stringContaining("dedicated worker"),
  });
  // A request that never reaches a server.
  const unreachable = await inMemory("laptop");
  await expect(sync(unreachable, httpExchange("http://127.0.0.1:1/sync"))).rejects.toMatchObject({
    code: "network",
  });
});

test("a value that JSON cannot hold is refused, where it would read back as another", () => {
  // `unknown` fields let anything through the types, so the run-time check is what refuses these.
  const db = new Db<{ things: Record<string, unknown> }>(memoryFile(), "laptop");
  const refused = (values: object, error: object) =>
    expect(() => db.insert("things", "a", values as never)).toThrow(expect.objectContaining(error));
  refused(
    { at: new Date(0) },
    {
      code: "invalid",
      message: expect.stringContaining("at .at it holds a Date"),
    },
  );
  refused({ tags: new Set(["a"]) }, { code: "invalid" });
  refused(
    { nested: { byId: new Map() } },
    {
      message: expect.stringContaining(".nested.byId"),
    },
  );
  refused({ count: NaN }, { code: "invalid" });
  refused(
    { list: [1, undefined] },
    {
      message: expect.stringContaining("[1]"),
    },
  );
  refused({ run() {} }, { code: "invalid" });
  const loop: Record<string, unknown> = { title: "a" };
  loop.self = { back: loop };
  refused(loop, {
    code: "invalid",
    message: expect.stringContaining("at .self.back it holds the object it is inside of"),
  });
  const deep: Record<string, unknown> = {};
  let inner = deep;
  for (let depth = 0; depth < 100_000; depth++) inner = inner.next = {};
  refused(deep, {
    code: "invalid",
    message: expect.stringContaining("too deeply"),
  });
  expect(db.collections()).toEqual([]);
  // What JSON holds is kept, and a field set to `undefined` is left out, as JSON leaves it out.
  db.insert("things", "b", {
    n: 1.5,
    list: [null, "a"],
    nested: { ok: true },
    skip: undefined,
  });
  expect(db.get("things", "b")).toEqual({
    list: [null, "a"],
    n: 1.5,
    nested: { ok: true },
  });
  // One object in two places is no loop, and is held twice.
  const twice = { ok: true };
  db.insert("things", "c", { first: twice, second: [twice] });
  expect(db.get("things", "c")).toEqual({
    first: { ok: true },
    second: [{ ok: true }],
  });
});

test("a number reads back as it was written, here and on another copy", async () => {
  type Numbers = { numbers: { n: number } };
  const db = new Db<Numbers>(memoryFile(), "server");
  // Fractions of every size, all with as many digits as a number holds.
  const written = Array.from({ length: 5000 }, (_, i) => Math.sin(i + 1) * 10 ** ((i % 40) - 20));
  written.push(941575.9207622869, 0.1 + 0.2, Number.MAX_VALUE, Number.MIN_VALUE, 2 ** 53, 1e21);
  db.transaction((tx) => {
    written.forEach((n, i) => tx.insert("numbers", String(i), { n }));
  });
  const other = new Db<Numbers>(memoryFile(), "phone");
  await sync(other, async (request) => db.answerSync(request));
  for (const copy of [db, other]) {
    const read = written.map((_, i) => copy.get("numbers", String(i))?.n);
    expect(read).toEqual(written);
  }
});

test("a query refuses `undefined` in a condition instead of matching more records", () => {
  const { db } = server();
  db.insert("todos", "a", { title: "Buy milk", done: false });
  const refused = { code: "invalid", message: expect.stringContaining("at .where.title") };
  const where = { done: false, title: undefined };
  expect(() => db.query("todos", { where })).toThrow(expect.objectContaining(refused));
  expect(() => db.count("todos", { where })).toThrow(expect.objectContaining(refused));
  expect(() => db.query("todos", { where: { any: [where] } })).toThrow(
    expect.objectContaining({
      message: expect.stringContaining("at .where.any[0].title"),
    }),
  );
  // An option left `undefined` is an option left out.
  expect(db.count("todos", { where: undefined })).toBe(1);
});

test("an async transaction is refused, and what it does afterwards fails quietly", async () => {
  const shared = await inMemory("laptop");
  const unhandled: unknown[] = [];
  const note = (error: unknown) => unhandled.push(error);
  process.on("unhandledRejection", note);
  try {
    await expect(
      shared.use((db) =>
        // @ts-expect-error The types refuse an async function.
        db.transaction(async (tx) => {
          null;
          tx.insert("todos", "a", { title: "Too late", done: false });
        }),
      ),
    ).rejects.toMatchObject({ code: "invalid" });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(unhandled).toEqual([]);
    expect(await shared.use((db) => db.get("todos", "a"))).toBeUndefined();
  } finally {
    process.off("unhandledRejection", note);
  }
});

test("a delete fails for an ID that was never used, and does nothing for a deleted one", async () => {
  const { db } = server();
  expect(() => db.delete("todos", "typo")).toThrow(expect.objectContaining({ code: "not-found" }));
  expect(db.deletedIds("todos")).toEqual([]);
  db.insert("todos", "a", { title: "Buy milk", done: false });
  db.delete("todos", "a");
  db.delete("todos", "a");
  expect(db.deletedIds("todos")).toEqual(["a"]);
  expect(() => db.insert("todos", "a", { title: "Again", done: false })).toThrow(
    expect.objectContaining({ code: "deleted" }),
  );
  expect(() => db.update("todos", "a", { done: true })).toThrow(
    expect.objectContaining({ code: "deleted" }),
  );
});

test("a request says which protocol it speaks, and a newer one is refused", async () => {
  const { db, requests, exchange } = server();
  const laptop = await inMemory("laptop");
  await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
  await sync(laptop, exchange);
  expect(requests.every((request) => request.v === 2)).toBe(true);
  expect(() => db.answerSync({ v: 3 })).toThrow(expect.objectContaining({ code: "version" }));
  // A request that asks for nothing is told the root.
  expect(db.answerSync({ v: 2 })).toEqual({ root: db.root()! });
});

test("sync over HTTP: a bad request is answered 400, and a failure carries its status", async () => {
  const { db } = server();
  const post = (body: string) =>
    handleSync(new Request("https://example.test/sync", { method: "POST", body }), db);
  expect((await post("not json")).status).toBe(400);
  const notOne = await post(JSON.stringify({ v: 2, ranges: "abc" }));
  expect([notOne.status, await notOne.text()]).toEqual([400, expect.stringContaining("`ranges`")]);
  const newer = await post(JSON.stringify({ v: 3 }));
  expect([newer.status, await newer.text()]).toEqual([400, expect.stringContaining("version 3")]);
  // A record that is not one is the request's fault too, and not damage in the server's file.
  const badRecord = await post(
    JSON.stringify({ v: 2, changes: [{ collection: "todos", id: "a", record: "nonsense" }] }),
  );
  expect([badRecord.status, await badRecord.text()]).toEqual([
    400,
    expect.stringContaining("todos/a"),
  ]);
  expect(db.root()).toBeUndefined();
  expect((await post("{}")).status).toBe(400);
  expect((await post(JSON.stringify({ v: 2 }))).status).toBe(200);
  expect((await handleSync(new Request("https://example.test/sync"), db)).status).toBe(405);

  // The client's half, with `fetch` going straight to the server's half.
  const realFetch = globalThis.fetch;
  const seen: (string | null)[] = [];
  let answer = (request: Request): Promise<Response> => handleSync(request, db);
  globalThis.fetch = async (url, init) => {
    const request = new Request(url as string, init);
    seen.push(request.headers.get("Authorization"));
    return answer(request);
  };
  try {
    const laptop = await inMemory("laptop");
    await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
    // A function gives the headers anew for each request.
    let token = 0;
    const exchange = httpExchange("https://example.test/sync", async () => ({
      Authorization: `Bearer ${++token}`,
    }));
    expect((await sync(laptop, exchange)).same).toBe(true);
    expect(seen.length).toBeGreaterThan(1);
    expect(seen).toEqual(seen.map((_, index) => `Bearer ${index + 1}`));
    // An object is sent as it is.
    await sync(
      laptop,
      httpExchange("https://example.test/sync", { Authorization: "Bearer fixed" }),
    );
    expect(seen.at(-1)).toBe("Bearer fixed");

    answer = async () => new Response("sign in again", { status: 401 });
    const refused = await sync(laptop, exchange).catch((error) => error);
    expect([refused.code, refused.status, refused.message]).toEqual([
      "http",
      401,
      "sync failed: 401 sign in again",
    ]);

    answer = (request) => handleSync(request, undefined);
    const gone = await sync(laptop, exchange).catch((error) => error);
    expect([gone.code, gone.status]).toEqual(["gone", 410]);
  } finally {
    globalThis.fetch = realFetch;
  }
});

test("an answer that is not one is refused, not taken for a copy with no records", async () => {
  const laptop = await inMemory("laptop");
  await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
  // For example, the body of a server's error, passed on without checking its status.
  const exchange = async () => ({ error: "unauthorized" }) as unknown as SyncReply;
  await expect(sync(laptop, exchange)).rejects.toThrow("`root`");
  expect(server().db.answerSync({ v: 2 })).toEqual({ root: null });
});

test("an answer that brings nothing asked for ends the sync, where it would have asked again without end", async () => {
  const { db, exchange } = server();
  db.insert("todos", "b", { title: "Call home", done: false });
  const laptop = await inMemory("laptop");
  await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
  const withoutRecords = async (request: SyncRequest) => ({
    ...(await exchange(request)),
    changes: undefined,
  });
  await expect(sync(laptop, withoutRecords)).rejects.toThrow("none of the records asked for");
  expect((await sync(laptop, exchange)).same).toBe(true);
});
