import { afterEach, expect, test } from "vite-plus/test";
import { openInMemory, type SharedDb, type Tx } from "@starlingdb/core";
import type { SyncFetch } from "@starlingdb/core/http";
import { createClient } from "../src/client";
import { defineDatabase } from "../src/database";
import { host } from "../src/host";
import { createClientInMemory } from "../src/memory";
import type { OpenOptions } from "../src/protocol";

/** Lets the messages already posted between the two sides arrive. */
function nextTask(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

type Task = { title: string; done: boolean };

type Schema = { tasks: Task };

function add(tx: Tx<Schema>, id: string, title: string) {
  tx.insert("tasks", id, { title, done: false });
}

const Tasks = defineDatabase<Schema>()({
  queries: {
    all: (tx) =>
      tx.query("tasks", { orderBy: { title: "asc" } }).map(({ id, values }) => ({ id, ...values })),
    count: (tx) => tx.count("tasks"),
    late: async () => 1,
    // A query's `tx` has no `insert`. This one reaches it anyway, as plain JavaScript could.
    sneak: (tx) => (tx as Tx<Schema>).insert("tasks", "sneaked", { title: "Sneaked", done: false }),
  },
  mutators: {
    add,
    toggle(tx, id: string) {
      const task = tx.get("tasks", id);
      if (!task) throw new Error(`no task ${id}`);
      tx.update("tasks", id, { done: !task.done });
      return !task.done;
    },
    addTwo(tx, first: string, second: string) {
      add(tx, first, first);
      add(tx, second, second); // Throws if `second` is taken.
    },
  },
});

const databases = { tasks: Tasks };

/** A page and a worker. Each file is created in memory the first time it's opened. */
function setup(fetch?: SyncFetch) {
  const files = new Map<string, Promise<SharedDb>>();
  /** What each file held when it was closed, as a file on disk would keep it. */
  const closed = new Map<string, Uint8Array>();
  const channel = new MessageChannel();
  host(channel.port1 as any, databases, {
    open(file, options) {
      const db = openInMemory({ ...options, bytes: closed.get(file) }).then((db) => ({
        ...db,
        async close() {
          closed.set(file, await db.toBytes());
          files.delete(file);
          await db.close();
        },
      }));
      files.set(file, db);
      return db;
    },
    async remove(file) {
      files.delete(file);
      closed.delete(file);
    },
  });
  // Each test says how its database is opened. The opener passes its options on unchanged.
  const starling = createClient(databases, {
    worker: () => channel.port2 as any,
    device: "laptop",
    open: { tasks: (options: OpenOptions) => options },
    fetch,
  });
  return { starling, files, closed, close: () => channel.port1.close() };
}

async function rejection(promise: Promise<unknown>): Promise<string> {
  try {
    await promise;
  } catch (error) {
    return (error as Error).message;
  }
  throw new Error("it resolved");
}

const realFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = realFetch;
});

test("actions write, and queries read, through the worker", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "tasks" });
  await db.mutate.add("b", "Call mum");
  await db.mutate.add("a", "Buy milk");
  expect(await db.mutate.toggle("a")).toBe(true);
  expect(await db.query.all()).toEqual([
    { id: "a", title: "Buy milk", done: true },
    { id: "b", title: "Call mum", done: false },
  ]);
  expect(await db.query.count()).toBe(2);
});

test("an action that throws writes nothing, and its call rejects with its error", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "tasks" });
  await db.mutate.add("x", "Taken");
  expect(await rejection(db.mutate.toggle("nope"))).toBe("no task nope");
  expect(await rejection(db.mutate.addTwo("y", "x"))).toBe("tasks/x already exists");
  expect((await db.query.all()).map((task) => task.id)).toEqual(["x"]); // Not "y", because the transaction rolled back.
});

test("onChange hears every action, and stops when asked", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "tasks" });
  let heard = 0;
  const stop = db.onChange(() => heard++);
  await db.mutate.add("a", "One");
  await db.mutate.add("b", "Two");
  await nextTask();
  expect(heard).toBe(2);
  stop();
  await db.mutate.add("c", "Three");
  await nextTask();
  expect(heard).toBe(2);
});

test("a query tells no one: a mutator that writes tells the page", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "reads" });
  let heard = 0;
  db.onChange(() => heard++);
  await db.query.all();
  await db.query.count();
  await nextTask();
  expect(heard).toBe(0);
  await db.mutate.add("a", "One");
  await nextTask();
  expect(heard).toBe(1);
});

test("an async query is refused", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "async" });
  expect(await rejection(db.query.late())).toContain("late is async");
});

test("a query that writes is refused, and writes nothing", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "sneak" });
  expect(await rejection(db.query.sneak())).toBe("sneak is a query, so it can't write");
  expect(await db.query.count()).toBe(0);
});

test("every error that the library throws has a code, as core's do", async () => {
  const { starling } = setup();
  const code = (promise: Promise<unknown>) => promise.catch((error) => error.code);
  const db = starling.open("tasks", { file: "codes" });
  expect(await code(db.query.late())).toBe("invalid");
  expect(await code(db.query.sneak())).toBe("invalid");
  expect(() => (starling.open as (name: string) => unknown)("nothing")).toThrow(
    expect.objectContaining({ code: "invalid" }),
  );
  expect(() =>
    starling.open("tasks", { file: "never-polls", sync: { url: "/api/sync", pollMs: -1 } }),
  ).toThrow(expect.objectContaining({ code: "invalid" }));
  expect(() =>
    createClient(databases, { worker: () => null as never, device: "", open: {} as never }),
  ).toThrow(expect.objectContaining({ code: "invalid" }));
  await db.close();
  expect(await code(db.query.all())).toBe("closed");
});

test("the client in memory needs no worker", async () => {
  const starling = createClientInMemory(databases, {
    device: "laptop",
    open: { tasks: () => ({ file: "memory" }) },
  });
  const db = starling.open("tasks");
  expect(starling.file("tasks")).toBe("memory");
  await db.mutate.add("a", "One");
  expect(await db.query.count()).toBe(1);
});

test("destroy deletes a database's file, open or not, and its calls then reject", async () => {
  const { starling, files, closed } = setup();
  const exists = () => files.has("old") || closed.has("old");
  const db = starling.open("tasks", { file: "old" });
  await db.mutate.add("a", "One");
  expect(exists()).toBe(true);
  await db.destroy();
  expect(exists()).toBe(false);
  expect(await rejection(db.query.all())).toBe("that database was closed");

  const again = starling.open("tasks", { file: "old" });
  await again.mutate.add("a", "One");
  await again.close();
  await starling.open("tasks", { file: "old" }).destroy(); // Opened again only to destroy it.
  expect(exists()).toBe(false);
  await starling.open("tasks", { file: "never-there" }).destroy(); // Nothing to delete is not an error.
});

test("a database opened only to be destroyed never syncs", async () => {
  let requests = 0;
  globalThis.fetch = (async () => {
    requests++;
    return new Response("no", { status: 500 });
  }) as unknown as typeof fetch;
  const { starling } = setup();
  await starling.open("tasks", { file: "left", sync: { url: "/api/sync" } }).destroy();
  await new Promise((resolve) => setTimeout(resolve, 10));
  expect(requests).toBe(0);
});

test("an error keeps its code, and a refused sync its status, across the worker", async () => {
  const { starling } = setup();
  globalThis.fetch = (async () =>
    new Response("sign in again", { status: 401 })) as unknown as typeof fetch;
  const db = starling.open("tasks", { file: "errors", sync: { url: "/api/sync" } });
  await db.mutate.add("a", "One");
  // `add` inserts, so a second one with the same ID fails in the database.
  expect(await db.mutate.add("a", "Again").catch((error) => error)).toMatchObject({
    code: "exists",
    message: "tasks/a already exists",
  });
  expect(await db.sync().catch((error) => error)).toMatchObject({
    status: 401,
    message: "sync failed: 401 sign in again",
  });
  // An error the app's own code threw has neither.
  const plain = await db.mutate.toggle("none").catch((error) => error);
  expect("code" in plain || "status" in plain).toBe(false);
});

test("it syncs with the server after each action, and reports its status", async () => {
  const server = await openInMemory({ device: "server" });
  globalThis.fetch = (async (_url: string, init: RequestInit) => {
    expect((init.headers as Record<string, string>).Authorization).toBe("Bearer key");
    return Response.json(await server.answerSync(JSON.parse(init.body as string)));
  }) as typeof fetch;

  const { starling } = setup();
  const db = starling.open("tasks", {
    file: "synced",
    sync: { url: "/api/sync", headers: { Authorization: "Bearer key" } },
  });
  expect(starling.status).toBe("syncing");
  const statuses: string[] = [];
  db.onStatus((status) => statuses.push(status));
  await db.mutate.add("a", "Sent");
  await db.sync();
  expect(await server.get("tasks", "a")).toEqual({ title: "Sent", done: false });
  expect(db.status).toBe("synced");
  expect(starling.status).toBe("synced");
  expect(statuses).toContain("synced");
});

test("onChange is called during a long sync, a few times a second, and for one that fails", async () => {
  const server = await openInMemory<Schema>({ device: "server" });
  await server.transaction((tx) => {
    for (let n = 0; n < 9000; n++) add(tx, `t${n}`, "x".repeat(200));
  });
  let left = Infinity;
  globalThis.fetch = (async (_url: string, init: RequestInit) => {
    if (left === 0) throw new Error("offline");
    left--;
    return Response.json(await server.answerSync(JSON.parse(init.body as string)));
  }) as typeof fetch;

  // The connection drops partway. The page still hears of the records that arrived.
  const { starling } = setup();
  left = 6;
  const cut = starling.open("tasks", { file: "cut", sync: { url: "/api/sync" } });
  let heard = 0;
  cut.onChange(() => heard++);
  await rejection(cut.sync());
  await nextTask();
  const arrived = await cut.query.count();
  expect(arrived).toBeGreaterThan(0);
  expect(arrived).toBeLessThan(9000);
  expect(heard).toBe(1);

  // While an answer takes its time, the page hears of what arrived before it.
  left = Infinity;
  const answer = globalThis.fetch;
  let resume = () => {};
  const held = new Promise<void>((resolve) => (resume = resolve));
  let requests = 0;
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    if (++requests === 7) await held;
    return answer(url, init);
  }) as typeof fetch;
  const slow = starling.open("tasks", { file: "slow", sync: { url: "/api/sync" } });
  await new Promise<void>((resolve) => slow.onChange(resolve));
  expect(requests).toBe(7);
  expect(slow.status).toBe("syncing");
  resume();
  await slow.sync();
  expect(await slow.query.count()).toBe(9000);
});

test("a server that's down makes it offline; one that answers 410 makes it gone, for good", async () => {
  const { starling } = setup();
  globalThis.fetch = (async () => {
    throw new TypeError("Failed to fetch");
  }) as unknown as typeof fetch;
  const db = starling.open("tasks", { file: "down", sync: { url: "/api/sync" } });
  expect(await rejection(db.sync())).toBe("the sync request to /api/sync did not get an answer");
  expect(db.status).toBe("offline");
  expect(starling.status).toBe("offline");

  globalThis.fetch = (async () =>
    new Response("closed", { status: 410 })) as unknown as typeof fetch;
  expect(await rejection(db.sync())).toBe("the server no longer has this database");
  expect(db.status).toBe("gone");
  expect(starling.status).toBe("synced"); // A database that's gone doesn't count against the rest.
  await db.sync(); // It also no longer tries to sync.
});

test("a fetch given to the client sends every request of a sync, from the page", async () => {
  const server = await openInMemory({ device: "server" });
  globalThis.fetch = (async () => {
    throw new Error("the worker's own fetch was used");
  }) as unknown as typeof fetch;
  const sent: { url: string; headers: Record<string, string> }[] = [];
  const { starling } = setup(async (url, init) => {
    sent.push({ url, headers: init.headers });
    return Response.json(await server.answerSync(JSON.parse(init.body)));
  });
  const db = starling.open("tasks", {
    file: "page-fetch",
    sync: { url: "https://sync.example/api/sync", headers: { "earlybird-app": "tasks" } },
  });
  await db.mutate.add("a", "Sent");
  await db.sync();
  expect(await server.get("tasks", "a")).toEqual({ title: "Sent", done: false });
  expect(db.status).toBe("synced");
  expect(sent[0]).toEqual({
    url: "https://sync.example/api/sync",
    headers: { "Content-Type": "application/json", "earlybird-app": "tasks" },
  });
});

test("through the page's fetch, a refused sync keeps its status, and a failed one goes offline", async () => {
  let answer: () => Promise<Response> = async () => new Response("sign in again", { status: 401 });
  const { starling } = setup(() => answer());
  const db = starling.open("tasks", { file: "page-fetch-errors", sync: { url: "/api/sync" } });
  expect(await db.sync().catch((error) => error)).toMatchObject({
    status: 401,
    message: "sync failed: 401 sign in again",
  });

  answer = async () => {
    throw new TypeError("Load failed");
  };
  expect(await db.sync().catch((error) => error)).toMatchObject({
    code: "network",
    message: "the sync request to /api/sync did not get an answer",
  });
  expect(db.status).toBe("offline");

  answer = async () => new Response("closed", { status: 410 });
  expect(await rejection(db.sync())).toBe("the server no longer has this database");
  expect(db.status).toBe("gone");
});

test("with pollMs, a write on the server arrives without a write here or a socket", async () => {
  const server = await openInMemory({ device: "server" });
  const { starling } = setup(async (_url, init) =>
    Response.json(await server.answerSync(JSON.parse(init.body))),
  );
  expect(() =>
    starling.open("tasks", { file: "never-polls", sync: { url: "/api/sync", pollMs: 0 } }),
  ).toThrow("sync.pollMs must be more than 0, not 0");

  const db = starling.open("tasks", { file: "polled", sync: { url: "/api/sync", pollMs: 5 } });
  await db.sync();
  const arrived = new Promise<void>((resolve) => db.onChange(resolve));
  await server.insert("tasks", "b", { title: "From another device", done: false });
  await arrived;
  expect(await db.query.all()).toEqual([{ id: "b", title: "From another device", done: false }]);
  await db.close();
});

test("opening a file twice gives one handle, which closes when both have closed", async () => {
  const { starling } = setup();
  const first = starling.open("tasks", { file: "shared" });
  const second = starling.open("tasks", { file: "shared" });
  expect(second).toBe(first);
  await first.mutate.add("a", "One");
  await first.close();
  expect(await second.query.count()).toBe(1); // Still open, because `second` hasn't closed.
  await second.close();
  expect(await rejection(second.query.count())).toBe("that database was closed");
  const again = starling.open("tasks", { file: "shared" });
  expect(again).not.toBe(first);
  expect(await again.query.count()).toBe(1);
});

test("the client hears every database's changes, and closes them all", async () => {
  const { starling } = setup();
  const one = starling.open("tasks", { file: "one" });
  const two = starling.open("tasks", { file: "two" });
  let heard = 0;
  starling.onChange(() => heard++);
  await one.mutate.add("a", "One");
  await two.mutate.add("b", "Two");
  await nextTask();
  expect(heard).toBe(2);
  await starling.close();
  expect(await rejection(one.query.count())).toBe("that database was closed");
});

// Type checks only. `tsc` checks them, and they never run.
async function typesOnly() {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "types" });
  const toggled: boolean = await db.mutate.toggle("a");
  const all: { id: string; title: string; done: boolean }[] = await db.query.all();
  // @ts-expect-error: `add` takes an ID and a title
  await db.mutate.add("only one");
  // @ts-expect-error: no such mutator
  await db.mutate.remove("a");
  // @ts-expect-error: a mutator isn't a query
  await db.query.add("a", "One");
  defineDatabase<Schema>()({
    // @ts-expect-error: a query's transaction can't write
    queries: { writes: (tx) => tx.insert("tasks", "a", { title: "One", done: false }) },
    mutators: {},
  });
  // @ts-expect-error: no such kind of database
  starling.open("notes", { file: "notes" });
  // @ts-expect-error: the page never sees the transaction
  db.tx;
  // @ts-expect-error: the opener takes options, not a promise of them
  starling.open("tasks", Promise.resolve({ file: "later" }));
  // @ts-expect-error: the opener takes an argument
  starling.open("tasks");
  // @ts-expect-error: every database needs an opener
  createClient(databases, { worker: () => null as never, device: "laptop", open: {} });
  // @ts-expect-error: the app gives the device name
  createClient(databases, { worker: () => null as never, open: { tasks: () => ({ file: "x" }) } });
  createClient(databases, {
    worker: () => null as never,
    device: "laptop",
    // @ts-expect-error: an opener takes one argument at most
    open: { tasks: (file: string, url: string) => ({ file, sync: { url } }) },
  });
  // @ts-expect-error: `add` takes strings
  await db.mutate.add("a", 1);
  return [toggled, all];
}
void typesOnly;
