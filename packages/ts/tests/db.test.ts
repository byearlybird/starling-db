import { expect, test } from "bun:test";
import { openMemory, sync } from "@byearlybird/starling-db";

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

const inMemory = (device: string) => openMemory<Schema>({ device });

test("an error says what kind it is in its code", async () => {
  await expect(openMemory({ device: "" })).rejects.toMatchObject({ code: "invalid" });
  const db = await inMemory("laptop");
  db.insert("todos", "a", { title: "Buy milk", done: false });
  expect(() => db.insert("todos", "a", { title: "Again", done: false })).toThrow(
    expect.objectContaining({ code: "exists" }),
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
  expect(new Set(devices).size).toBe(3);

  const [first, second] = [await written("d", "laptop"), await written("e", "laptop")];
  for (const device of [first, second]) expect(device).toStartWith("laptop-");
  expect(first).not.toBe(second);
});

test("what a database holds is read as plain JavaScript", async () => {
  const db = await openMemory<{ todos: Record<string, unknown> }>({ device: "laptop" });
  const shared = { city: "Oslo" };
  const milk = { title: "Buy milk", tags: ["errand", null], n: 1.5, place: shared, also: [shared] };
  db.insert("todos", "a", { ...milk, skipped: undefined });
  db.insert("todos", "b", { title: "Ship" });
  db.update("todos", "b", { title: "Ship it" });

  // A field set to `undefined` is left out, as JSON leaves it out.
  expect(db.get("todos", "a")).toEqual(milk);
  expect(db.get("todos", "missing")).toBeUndefined();
  expect(db.query("todos")).toEqual([
    { id: "a", values: milk },
    { id: "b", values: { title: "Ship it" } },
  ]);
  expect(db.stamps("todos", "b")).toEqual({
    title: { counter: 2, device: expect.stringMatching(/^laptop-/) },
  });
});

test("a value that JSON cannot hold is refused, where it would read back as another", async () => {
  // `unknown` fields let anything through the types, so the run-time check is what refuses these.
  const db = await openMemory<{ things: Record<string, unknown> }>({ device: "laptop" });
  const loop: Record<string, unknown> = { title: "a" };
  loop.self = { back: loop };
  const deep: Record<string, unknown> = {};
  let inner = deep;
  for (let depth = 0; depth < 100_000; depth++) inner = inner.next = {};

  for (const values of [
    { at: new Date(0) },
    { tags: new Set(["a"]) },
    { nested: { byId: new Map() } },
    { count: NaN },
    { list: [1, undefined] },
    { run() {} },
    loop,
    deep,
  ]) {
    expect(() => db.insert("things", "a", values as never)).toThrow(
      expect.objectContaining({ code: "invalid" }),
    );
  }
  expect(db.collections()).toEqual([]);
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
  const refused = expect.objectContaining({ code: "invalid" });
  const where = { done: false, title: undefined };
  expect(() => db.query("todos", { where })).toThrow(refused);
  expect(() => db.count("todos", { where })).toThrow(refused);
  expect(() => db.query("todos", { where: { any: [where] } })).toThrow(refused);
  // An option left `undefined` is an option left out.
  expect(db.count("todos", { where: undefined })).toBe(1);
});

test("an async transaction is refused, and writes nothing", async () => {
  const laptop = await inMemory("laptop");
  expect(() =>
    // @ts-expect-error The types refuse an async function.
    laptop.transaction(async (tx) => {
      await Promise.resolve();
      tx.insert("todos", "a", { title: "Too late", done: false });
    }),
  ).toThrow(expect.objectContaining({ code: "invalid" }));
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(laptop.get("todos", "a")).toBeUndefined();
});
