import { expect, test } from "bun:test";
import { memoryFile, openMemory, sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/web";
import type { Changed, Exchange, SyncReply, SyncRequest, Tx } from "@byearlybird/starling-db";
import init, { Db } from "@byearlybird/starling-db/wasm";

await init();

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

const inMemory = (device: string) => openMemory<Schema>({ device });

/** A server's copy, and a record of what was asked of it. */
function server() {
  const db = new Db<Schema>(memoryFile(), "server");
  const requests: SyncRequest[] = [];
  const replies: SyncReply[] = [];
  const state = { beforeReply: async () => {} };
  async function exchange(request: SyncRequest): Promise<SyncReply> {
    requests.push(request);
    const reply = db.answerSync(structuredClone(request));
    await state.beforeReply();
    replies.push(reply);
    return structuredClone(reply);
  }
  return { db, requests, replies, state, exchange };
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
  const { db, requests, replies, exchange } = server();
  const [laptop, phone] = [await inMemory("laptop"), await inMemory("phone")];
  laptop.insert("todos", "a", { title: "Buy milk", done: false });
  phone.insert("todos", "b", { title: "Call home", done: false });

  expect(await syncAll(laptop, exchange)).toEqual({ changed: [], same: true });
  // The laptop sent its root, learned that the server holds nothing, and sent its record.
  expect(requests).toEqual([
    { v: 3, ranges: [["", null, laptop.root()!]] },
    { v: 3, changes: [expect.objectContaining({ id: "a" })] },
  ]);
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
  expect(laptop.get("todos", "a")).toEqual({
    title: "Buy oat milk",
    done: true,
  });
  expect(phone.get("todos", "a")).toEqual({
    title: "Buy oat milk",
    done: true,
  });

  requests.length = replies.length = 0;
  await sync(phone, exchange);
  expect(requests).toEqual([{ v: 3, ranges: [["", null, db.root()!]] }]);
  expect(replies).toEqual([{ root: db.root()!, ranges: [null] }]);
});

test("a database whose steps are promises syncs too", async () => {
  const { db, exchange } = server();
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
  expect(lists.flat().length).toBe(phone.count("todos"));
});

test("a record written while a request is out goes with the same call", async () => {
  const { db, state, exchange } = server();
  const laptop = await inMemory("laptop");
  laptop.transaction(todos(500));
  await sync(laptop, exchange);
  db.update("todos", "t0100", { done: true });

  state.beforeReply = async () => {
    state.beforeReply = async () => {};
    laptop.insert("todos", "b", { title: "Call home", done: false });
  };
  // The write lands between the steps of the comparison. The roots differ at the end, so the
  // sync compares again.
  expect(await syncAll(laptop, exchange)).toEqual({
    changed: [{ collection: "todos", id: "t0100" }],
    same: true,
  });
  expect(laptop.root()).toBe(db.root());
  expect(db.count("todos")).toBe(501);
});

test("a Db syncs too, any copy can answer, and an error in onChange leaves what arrived", async () => {
  const laptop = new Db<Schema>(memoryFile(), "laptop");
  const phone = await inMemory("phone");
  laptop.insert("todos", "a", { title: "Buy milk", done: false });
  phone.insert("todos", "b", { title: "Call home", done: false });
  const answer: Exchange = (request) => phone.answerSync(request);

  // The phone's root differs, so it answers with a list of its records. From that, the laptop knows
  // which records differ. It asks for one and sends the other.
  const requests: SyncRequest[] = [];
  const synced = await syncAll(laptop, async (request) => {
    requests.push(request);
    return answer(request);
  });
  expect(synced).toEqual({ changed: [{ collection: "todos", id: "b" }], same: true });
  expect(requests).toEqual([
    { v: 3, ranges: [["", null, expect.any(String)]] },
    {
      v: 3,
      want: [["todos/b"]],
      changes: [expect.objectContaining({ id: "a" })],
    },
  ]);

  phone.insert("todos", "c", { title: "Read", done: false });
  const mine = new Error("mine");
  const onChange = () => {
    throw mine;
  };
  await expect(sync(laptop, answer, { onChange })).rejects.toBe(mine);
  expect(laptop.get("todos", "c")).toMatchObject({ title: "Read" });
  expect(await sync(laptop, answer)).toEqual({ same: true });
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
  expect(() => db.query("todos", { limit: 0 })).toThrow(
    expect.objectContaining({ code: "invalid" }),
  );
});

test("each open writes under a device name of its own, after the one it was given", async () => {
  let bytes: Uint8Array | undefined;
  const written = async (id: string, device?: string) => {
    const db = await openMemory<Schema>({ bytes, device });
    db.insert("todos", id, { title: "Buy milk", done: false });
    const stamp = db.stamps("todos", id)!.title!;
    bytes = db.toBytes();
    db.close();
    return stamp.device;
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

  const [first, second] = [await written("d", "laptop"), await written("e", "laptop")];
  for (const device of [first, second]) expect(device).toMatch(/^laptop-[0-9a-f]{12}$/);
  expect(first).not.toBe(second);
});

test("every error StarlingDB throws has a code", async () => {
  await expect(openMemory({ device: "" })).rejects.toMatchObject({ code: "invalid" });
  const phone = await inMemory("phone");
  phone.close();
  expect(() => phone.get("todos", "a")).toThrow(expect.objectContaining({ code: "closed" }));
  // A browser's `open` needs a dedicated worker's file storage, which Bun has not.
  await expect(open("app.starling")).rejects.toMatchObject({
    code: "invalid",
    message: expect.stringContaining("dedicated worker"),
  });
  // An error that the exchange throws reaches the caller as it is.
  const offline = new Error("offline");
  const unreachable = await inMemory("laptop");
  await expect(sync(unreachable, () => Promise.reject(offline))).rejects.toBe(offline);
});

test("what a database holds is read as plain JavaScript", () => {
  const db = new Db(memoryFile(), "laptop");
  const milk = { title: "Buy milk", tags: ["errand"], place: { city: "Oslo" }, note: null };
  db.insert("todos", "a", milk);
  db.insert("todos", "b", { title: "Ship", tags: [] });
  db.update("todos", "b", { title: "Ship it" });

  expect(db.get("todos", "a")).toEqual(milk);
  expect(db.get("todos", "missing")).toBeUndefined();
  expect(db.query("todos", { where: { tags: { contains: "errand" } } })).toEqual([
    { id: "a", values: milk },
  ]);
  expect(db.query("todos", { where: { place: { where: { city: "Oslo" } } } })).toEqual([
    { id: "a", values: milk },
  ]);
  expect(db.query("todos").map(({ id }) => id)).toEqual(["a", "b"]);
  expect(db.collections()).toEqual(["todos"]);
  const device = expect.stringMatching(/^laptop-/);
  expect(db.stamps("todos", "b")).toEqual({
    tags: { counter: 1, device },
    title: { counter: 2, device },
  });

  db.delete("todos", "b");
  expect(db.stamps("todos", "b")).toBeUndefined();
  expect(db.deletedIds("todos")).toEqual(["b"]);

  const kept = db.transaction((tx) => () => tx.count("todos"));
  expect(kept).toThrow("has ended");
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
  const laptop = await inMemory("laptop");
  const unhandled: unknown[] = [];
  const note = (error: unknown) => unhandled.push(error);
  process.on("unhandledRejection", note);
  try {
    expect(() =>
      // @ts-expect-error The types refuse an async function.
      laptop.transaction(async (tx) => {
        await Promise.resolve();
        tx.insert("todos", "a", { title: "Too late", done: false });
      }),
    ).toThrow(
      expect.objectContaining({
        code: "invalid",
        message: expect.stringContaining("must not be async"),
      }),
    );
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(unhandled).toEqual([]);
    expect(laptop.get("todos", "a")).toBeUndefined();
  } finally {
    process.off("unhandledRejection", note);
  }
});

test("a request that is not one is refused, and writes nothing", () => {
  const { db } = server();
  const refused = (request: unknown, error: object) =>
    expect(() => db.answerSync(request as SyncRequest)).toThrow(expect.objectContaining(error));
  refused({}, { code: "invalid" });
  refused(
    { v: 3, ranges: "abc" },
    { code: "invalid", message: expect.stringContaining("`ranges`") },
  );
  // A record that is not one is the request's fault too, and not damage in this copy's file.
  refused(
    { v: 3, changes: [{ collection: "todos", id: "a", record: "nonsense" }] },
    { code: "invalid", message: expect.stringContaining("todos/a") },
  );
  expect(db.root()).toBeUndefined();
});
