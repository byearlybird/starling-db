import { afterEach, expect, test } from "vite-plus/test";
import { openInMemory, type SharedDb } from "@starlingdb/core";
import { createClient } from "../src/client";
import { Database } from "../src/database";
import { host } from "../src/host";
import { createClientInMemory } from "../src/memory";
import type { OpenOptions } from "../src/protocol";

/** Lets the messages already posted between the two sides arrive. */
function nextTask(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

type Task = { title: string; done: boolean };

class Tasks extends Database<{ tasks: Task }> {
  add(id: string, title: string) {
    this.tx.insert("tasks", id, { title, done: false });
  }
  toggle(id: string) {
    const task = this.tx.get("tasks", id);
    if (!task) throw new Error(`no task ${id}`);
    this.tx.update("tasks", id, { done: !task.done });
    return !task.done;
  }
  addTwo(first: string, second: string) {
    this.add(first, first);
    this.add(second, second); // Throws if `second` is taken.
  }
  all() {
    return this.tx
      .query("tasks", { orderBy: { field: "title" } })
      .map(({ id, values }) => ({ id, ...values }));
  }
  count() {
    return this.tx.count("tasks");
  }
  async late() {
    return 1;
  }
}

const databases = { tasks: Tasks };

/** A page and a worker. Each file is created in memory the first time it's opened. */
function setup() {
  const files = new Map<string, Promise<SharedDb>>();
  /** What each file held when it was closed, as a file on disk would keep it. */
  const closed = new Map<string, Uint8Array>();
  const channel = new MessageChannel();
  host(channel.port1 as any, databases, {
    open(file, device) {
      const db = openInMemory(device, closed.get(file)).then((db) => ({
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
  await db.add("b", "Call mum");
  await db.add("a", "Buy milk");
  expect(await db.toggle("a")).toBe(true);
  expect(await db.all()).toEqual([
    { id: "a", title: "Buy milk", done: true },
    { id: "b", title: "Call mum", done: false },
  ]);
  expect(await db.count()).toBe(2);
});

test("an action that throws writes nothing, and its call rejects with its error", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "tasks" });
  await db.add("x", "Taken");
  expect(await rejection(db.toggle("nope"))).toBe("no task nope");
  expect(await rejection(db.addTwo("y", "x"))).toBe("tasks/x already exists");
  expect((await db.all()).map((task) => task.id)).toEqual(["x"]); // Not "y", because the transaction rolled back.
});

test("onChange hears every action, and stops when asked", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "tasks" });
  let heard = 0;
  const stop = db.onChange(() => heard++);
  await db.add("a", "One");
  await db.add("b", "Two");
  await nextTask();
  expect(heard).toBe(2);
  stop();
  await db.add("c", "Three");
  await nextTask();
  expect(heard).toBe(2);
});

test("a class can't name a method as a handle's own", () => {
  class Clashes extends Database<{}> {
    sync() {}
  }
  const client = createClient(
    { clashes: Clashes },
    {
      worker: () => new MessageChannel().port1 as any,
      device: "x",
      open: { clashes: () => ({ file: "c" }) },
    },
  );
  expect(() => client.open("clashes")).toThrow('"sync"');
});

test("a method that reads only tells no one: one that writes tells the page", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "reads" });
  let heard = 0;
  db.onChange(() => heard++);
  await db.all();
  await db.count();
  await nextTask();
  expect(heard).toBe(0);
  await db.add("a", "One");
  await nextTask();
  expect(heard).toBe(1);
});

test("an async method is refused", async () => {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "async" });
  expect(await rejection(db.late())).toContain("late is async");
});

test("each call gets a new instance, so a field keeps nothing between calls", async () => {
  class Counts extends Database<{}> {
    calls = 0;
    call() {
      return ++this.calls;
    }
  }
  const starling = createClientInMemory(
    { counts: Counts },
    { open: { counts: () => ({ file: "counts" }) } },
  );
  const db = starling.open("counts");
  expect(starling.file("counts")).toBe("counts");
  expect([await db.call(), await db.call()]).toEqual([1, 1]);
});

test("a closed database's calls reject; destroy removes its files", async () => {
  const { starling, files, closed } = setup();
  const db = starling.open("tasks", { file: "gone" });
  await db.add("a", "One");
  await db.destroy();
  expect(files.has("gone.starling") || closed.has("gone.starling")).toBe(false);
  expect(await rejection(db.all())).toBe("that database was closed");
});

test("remove deletes a database's files, sealed or not, closing it first if it's open", async () => {
  const { starling, files, closed } = setup();
  const left = () => [...files.keys(), ...closed.keys()].filter((file) => file.startsWith("old"));
  const db = starling.open("tasks", {
    file: "old",
    secret: crypto.getRandomValues(new Uint8Array(32)),
  });
  await db.add("a", "One");
  expect(left().length).toBeGreaterThan(0);
  await starling.remove("tasks", { file: "old" }); // Removed while open, by its name alone, without its secret.
  expect(left()).toEqual([]);
  expect(await rejection(db.all())).toBe("that database was closed");

  const again = starling.open("tasks", {
    file: "old",
    secret: crypto.getRandomValues(new Uint8Array(32)),
  });
  await again.add("a", "One");
  await again.close();
  await starling.remove("tasks", { file: "old" }); // Removed while closed.
  expect(left()).toEqual([]);
  await starling.remove("tasks", { file: "never-there" }); // Nothing to delete is not an error.
});

test("a sealed database keeps a second file, the sealed mirror", async () => {
  const { starling, files } = setup();
  const db = starling.open("tasks", {
    file: "secret",
    secret: crypto.getRandomValues(new Uint8Array(32)),
  });
  await db.add("a", "Hidden");
  expect([...files.keys()].sort()).toEqual(["secret.sealed", "secret.starling"]);
  const mirror = await files.get("secret.sealed")!;
  expect(JSON.stringify(await mirror.changes())).not.toContain("Hidden");
});

test("it syncs with the server after each action, and reports its status", async () => {
  const server = await openInMemory("server");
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
  await db.add("a", "Sent");
  await db.sync();
  expect(await server.get("tasks", "a")).toEqual({ title: "Sent", done: false });
  expect(db.status).toBe("synced");
  expect(starling.status).toBe("synced");
  expect(statuses).toContain("synced");
});

test("a server that's down makes it offline; one that answers 410 makes it gone, for good", async () => {
  const { starling } = setup();
  globalThis.fetch = (async () => {
    throw new TypeError("Failed to fetch");
  }) as unknown as typeof fetch;
  const db = starling.open("tasks", { file: "down", sync: { url: "/api/sync" } });
  expect(await rejection(db.sync())).toBe("Failed to fetch");
  expect(db.status).toBe("offline");
  expect(starling.status).toBe("offline");

  globalThis.fetch = (async () =>
    new Response("closed", { status: 410 })) as unknown as typeof fetch;
  expect(await rejection(db.sync())).toBe("the server no longer has this database");
  expect(db.status).toBe("gone");
  expect(starling.status).toBe("synced"); // A database that's gone doesn't count against the rest.
  await db.sync(); // It also no longer tries to sync.
});

test("opening a file twice gives one handle, which closes when both have closed", async () => {
  const { starling } = setup();
  const first = starling.open("tasks", { file: "shared" });
  const second = starling.open("tasks", { file: "shared" });
  expect(second).toBe(first);
  await first.add("a", "One");
  await first.close();
  expect(await second.count()).toBe(1); // Still open, because `second` hasn't closed.
  await second.close();
  expect(await rejection(second.count())).toBe("that database was closed");
  const again = starling.open("tasks", { file: "shared" });
  expect(again).not.toBe(first);
  expect(await again.count()).toBe(1);
});

test("the client hears every database's changes, and closes them all", async () => {
  const { starling } = setup();
  const one = starling.open("tasks", { file: "one" });
  const two = starling.open("tasks", { file: "two" });
  let heard = 0;
  starling.onChange(() => heard++);
  await one.add("a", "One");
  await two.add("b", "Two");
  await nextTask();
  expect(heard).toBe(2);
  await starling.close();
  expect(await rejection(one.count())).toBe("that database was closed");
});

// Type checks only. `tsc` checks them, and they never run.
async function typesOnly() {
  const { starling } = setup();
  const db = starling.open("tasks", { file: "types" });
  const toggled: boolean = await db.toggle("a");
  const all: { id: string; title: string; done: boolean }[] = await db.all();
  // @ts-expect-error: `add` takes an ID and a title
  await db.add("only one");
  // @ts-expect-error: no such action or query
  await db.remove("a");
  // @ts-expect-error: no such kind of database
  starling.open("notes", { file: "notes" });
  // @ts-expect-error: the page never sees the transaction
  db.tx;
  // @ts-expect-error: the opener takes options, not a promise of them
  starling.open("tasks", Promise.resolve({ file: "later" }));
  // @ts-expect-error: the opener takes an argument
  starling.open("tasks");
  // @ts-expect-error: every database needs an opener
  createClient(databases, { worker: () => null as never, open: {} });
  createClient(databases, {
    worker: () => null as never,
    // @ts-expect-error: an opener takes one argument at most
    open: { tasks: (file: string, secret: Uint8Array) => ({ file, secret }) },
  });
  // @ts-expect-error: `add` takes strings
  await db.add("a", 1);
  return [toggled, all];
}
void typesOnly;
