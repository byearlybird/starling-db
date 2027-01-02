import { expect, test } from "bun:test";
import { openMemory, sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/web";

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

const inMemory = (device: string) => openMemory<Schema>({ device });

test("an error says what kind it is in its code", async () => {
  await expect(openMemory({ device: "" })).rejects.toMatchObject({ code: "invalid" });
  const db = await inMemory("laptop");
  db.insert("todos", "a", { title: "Buy milk", done: false });
  expect(() => db.insert("todos", "a", { title: "Again", done: false })).toThrow(
    expect.objectContaining({ code: "exists", message: "todos/a already exists" }),
  );
  db.transaction((tx) => {
    expect(() => tx.update("todos", "none", {})).toThrow(
      expect.objectContaining({ code: "not-found" }),
    );
  });
  db.close();
  expect(() => db.get("todos", "a")).toThrow(expect.objectContaining({ code: "closed" }));
});

test("an error that a transaction's function throws comes back as it is", async () => {
  const db = await inMemory("laptop");
  const mine = new Error("mine");
  expect(() =>
    db.transaction(() => {
      throw mine;
    }),
  ).toThrow(mine);
});

test("a browser's open is refused where there is no dedicated worker's file storage", async () => {
  await expect(open("app.starling")).rejects.toMatchObject({
    code: "invalid",
    message: expect.stringContaining("dedicated worker"),
  });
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
  const other = await openMemory<Schema>();
  other.insert("todos", "c", { title: "Ship", done: false });
  const devices = [
    await written("a"),
    await written("b"), // the same file, opened again
    other.stamps("todos", "c")!.title!.device,
  ];
  for (const device of devices) expect(device).toMatch(/^[0-9a-f]{12}$/);
  expect(new Set(devices).size).toBe(3);

  const [first, second] = [await written("d", "laptop"), await written("e", "laptop")];
  for (const device of [first, second]) expect(device).toMatch(/^laptop-[0-9a-f]{12}$/);
  expect(first).not.toBe(second);
});

test("what a database holds is read as plain JavaScript", async () => {
  const db = await openMemory({ device: "laptop" });
  const milk = { title: "Buy milk", tags: ["errand"], place: { city: "Oslo" }, note: null };
  db.insert("todos", "a", milk);
  db.insert("todos", "b", { title: "Ship", tags: [] });
  db.update("todos", "b", { title: "Ship it" });

  expect(db.get("todos", "a")).toEqual(milk);
  expect(db.get("todos", "missing")).toBeUndefined();
  expect(db.query("todos")).toEqual([
    { id: "a", values: milk },
    { id: "b", values: { title: "Ship it", tags: [] } },
  ]);
  expect(db.collections()).toEqual(["todos"]);
  const device = expect.stringMatching(/^laptop-/);
  expect(db.stamps("todos", "b")).toEqual({
    tags: { counter: 1, device },
    title: { counter: 2, device },
  });
  expect(db.stamps("todos", "missing")).toBeUndefined();
});

test("a value that JSON cannot hold is refused, where it would read back as another", async () => {
  // `unknown` fields let anything through the types, so the run-time check is what refuses these.
  const db = await openMemory<{ things: Record<string, unknown> }>({ device: "laptop" });
  const loop: Record<string, unknown> = { title: "a" };
  loop.self = { back: loop };
  const deep: Record<string, unknown> = {};
  let inner = deep;
  for (let depth = 0; depth < 100_000; depth++) inner = inner.next = {};

  const refused: [values: object, problem: string][] = [
    [{ at: new Date(0) }, "at .at it holds a Date"],
    [{ tags: new Set(["a"]) }, "at .tags it holds a Set"],
    [{ nested: { byId: new Map() } }, "at .nested.byId it holds a Map"],
    [{ count: NaN }, "at .count it holds NaN"],
    [{ list: [1, undefined] }, "at .list[1] it holds undefined"],
    [{ run() {} }, "at .run it holds a function"],
    [loop, "at .self.back it holds the object it is inside of"],
    [deep, "it is nested too deeply"],
  ];
  for (const [values, problem] of refused) {
    expect(() => db.insert("things", "a", values as never)).toThrow(
      expect.objectContaining({ code: "invalid", message: expect.stringContaining(problem) }),
    );
  }
  expect(db.collections()).toEqual([]);
});

test("a value that JSON holds is kept, and a field set to `undefined` is left out", async () => {
  const db = await openMemory<{ things: Record<string, unknown> }>({ device: "laptop" });
  db.insert("things", "a", {
    n: 1.5,
    list: [null, "a"],
    nested: { ok: true },
    skip: undefined,
  });
  expect(db.get("things", "a")).toEqual({
    list: [null, "a"],
    n: 1.5,
    nested: { ok: true },
  });
  // One object in two places is no loop, and is held twice.
  const twice = { ok: true };
  db.insert("things", "b", { first: twice, second: [twice] });
  expect(db.get("things", "b")).toEqual({
    first: { ok: true },
    second: [{ ok: true }],
  });
});

test("a number reads back as it was written, here and on another copy", async () => {
  type Numbers = { numbers: { n: number } };
  const db = await openMemory<Numbers>({ device: "server" });
  // Fractions of every size, all with as many digits as a number holds.
  const written = Array.from({ length: 5000 }, (_, i) => Math.sin(i + 1) * 10 ** ((i % 40) - 20));
  written.push(941575.9207622869, 0.1 + 0.2, Number.MAX_VALUE, Number.MIN_VALUE, 2 ** 53, 1e21);
  db.transaction((tx) => {
    written.forEach((n, i) => tx.insert("numbers", String(i), { n }));
  });
  const other = await openMemory<Numbers>({ device: "phone" });
  await sync(other, async (request) => db.answerSync(request));
  for (const copy of [db, other]) {
    const read = written.map((_, i) => copy.get("numbers", String(i))?.n);
    expect(read).toEqual(written);
  }
});

test("a query refuses `undefined` in a condition instead of matching more records", async () => {
  const db = await inMemory("laptop");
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
