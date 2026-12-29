import { expect, test } from "bun:test";
import { memory, open } from "@byearlybird/starling-db";
import type { FileAdapter, HeldDb } from "@byearlybird/starling-db";

type Schema = { counters: { count: number } };

const openIn = (adapter: FileAdapter) => open<Schema>("counters", { device: "laptop", adapter });

test("a file in memory keeps its records when closed, until it is removed", async () => {
  const adapter = memory();
  const shared = await openIn(adapter);
  await shared.use((db) => db.insert("counters", "c", { count: 1 }));
  await adapter.remove("counters"); // Does nothing, because the file is open.
  await shared.close();

  const again = await openIn(adapter);
  expect(await again.use((db) => db.get("counters", "c"))).toEqual({ count: 1 });
  await again.close();
  await adapter.remove("counters");
  expect(await (await openIn(adapter)).use((db) => db.count("counters"))).toBe(0);
});

test("files in memory are listed, open or not, until they are removed", async () => {
  const adapter = memory({ given: await (await openIn(memory())).use((db) => db.toBytes()) });
  const shared = await openIn(adapter);
  expect((await adapter.list()).sort()).toEqual(["counters", "given"]);
  await shared.close();
  await adapter.remove("given");
  expect(await adapter.list()).toEqual(["counters"]);
});

test("a database starts from the bytes it is given, and leaves them alone", async () => {
  const shared = await openIn(memory());
  await shared.use((db) => db.insert("counters", "c", { count: 1 }));
  const bytes = await shared.use((db) => db.toBytes());
  const before = bytes.slice();

  const copy = await openIn(memory({ counters: bytes }));
  expect(await copy.use((db) => db.root())).toBe(await shared.use((db) => db.root()));
  await copy.use((db) => db.update("counters", "c", { count: 2 }));
  expect(bytes).toEqual(before);

  const damaged = memory({ counters: new TextEncoder().encode("not a database") });
  await expect(openIn(damaged)).rejects.toMatchObject({ code: "damaged" });
});

test("databases that share a file take turns, and lose no write", async () => {
  const adapter = memory();
  const sharing = await Promise.all([openIn(adapter), openIn(adapter), openIn(adapter)]);
  await sharing[0].use((db) => db.insert("counters", "c", { count: 0 }));
  const rounds = 50;
  // Reads, then writes, outside a transaction. Another's write between the two would be lost.
  const addOne = (shared: (typeof sharing)[number]) =>
    shared.use((db) => db.update("counters", "c", { count: db.get("counters", "c")!.count + 1 }));
  await Promise.all(
    sharing.map(async (shared) => {
      for (let round = 0; round < rounds; round++) await addOne(shared);
    }),
  );
  for (const shared of sharing) {
    expect(await shared.use((db) => db.get("counters", "c"))).toEqual({
      count: rounds * sharing.length,
    });
  }

  await sharing[0].close();
  await expect(sharing[0].use((db) => db.root())).rejects.toMatchObject({ code: "closed" });
  expect(await sharing[1].use((db) => db.count("counters"))).toBe(1);

  // A `db` kept past its function works no longer once another has the file.
  let kept: HeldDb<Schema> | undefined;
  await sharing[1].use((db) => void (kept = db));
  await sharing[2].use((db) => db.root());
  expect(() => kept!.root()).toThrow(expect.objectContaining({ code: "closed" }));
});

test("a database that fails to open leaves its file to others", async () => {
  const adapter = memory();
  await expect(open("counters", { device: "", adapter })).rejects.toMatchObject({
    code: "invalid",
  });
  const shared = await openIn(adapter);
  await shared.use((db) => db.insert("counters", "c", { count: 1 }));
  expect(await shared.use((db) => db.count("counters"))).toBe(1);
});

test("calls made before `close` finish, and later ones are refused, while the file is awaited", async () => {
  const adapter = memory();
  const shared = await openIn(adapter);
  const other = await openIn(adapter); // Takes the file from `shared`.
  const before = shared.use((db) => db.count("counters"));
  const closing = shared.close();
  const after = shared.use((db) => db.count("counters"));
  await expect(after).rejects.toMatchObject({ code: "closed" });
  expect(await before).toBe(0);
  await closing;
  expect(await other.use((db) => db.count("counters"))).toBe(0);
});

test("an adapter that throws at once fails that call only", async () => {
  const files = memory();
  let isBroken = false;
  const adapter: FileAdapter = {
    ...files,
    open(name, onWanted) {
      if (isBroken) throw new Error("broken");
      return files.open(name, onWanted);
    },
  };
  const shared = await openIn(adapter);
  await openIn(files); // Takes the file from `shared`.
  isBroken = true;
  await expect(shared.use((db) => db.root())).rejects.toThrow("broken");
  isBroken = false;
  expect(await shared.use((db) => db.count("counters"))).toBe(0);
  await shared.close();
});

test("a `use` function's own error comes back, and the function must not be async", async () => {
  const shared = await openIn(memory());
  const mine = new Error("mine");
  const failed = shared.use((db) => {
    db.insert("counters", "kept", { count: 1 });
    throw mine;
  });
  await expect(failed).rejects.toBe(mine);
  expect(await shared.use((db) => db.count("counters"))).toBe(1); // Written before the error, so it stays.

  const refused = { code: "invalid", message: expect.stringContaining("must not be async") };
  // @ts-expect-error The types refuse an async function.
  await expect(shared.use(async (db) => db.count("counters"))).rejects.toMatchObject(refused);
  await expect(
    // @ts-expect-error
    shared.use(async () => {
      throw mine;
    }),
  ).rejects.toMatchObject(refused);
});
