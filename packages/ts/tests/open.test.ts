import { expect, test } from "vite-plus/test";
import { memory, open } from "@starlingdb/core";
import type { FileAdapter } from "@starlingdb/core";

type Schema = { counters: { count: number } };

const openIn = (adapter: FileAdapter) => open<Schema>("counters", { device: "laptop", adapter });

test("a file in memory keeps its records when closed, until it is removed", async () => {
  const adapter = memory();
  const db = await openIn(adapter);
  await db.insert("counters", "c", { count: 1 });
  await adapter.remove("counters"); // Does nothing, because the file is open.
  await db.close();

  const again = await openIn(adapter);
  expect(await again.get("counters", "c")).toEqual({ count: 1 });
  await again.close();
  await adapter.remove("counters");
  expect(await (await openIn(adapter)).count("counters")).toBe(0);
});

test("a database starts from the bytes it is given, and leaves them alone", async () => {
  const db = await openIn(memory());
  await db.insert("counters", "c", { count: 1 });
  const bytes = await db.toBytes();
  const before = bytes.slice();

  const copy = await openIn(memory({ counters: bytes }));
  expect(await copy.root()).toBe(await db.root());
  await copy.update("counters", "c", { count: 2 });
  expect(bytes).toEqual(before);

  const damaged = memory({ counters: new TextEncoder().encode("not a database") });
  await expect(openIn(damaged)).rejects.toMatchObject({ code: "damaged" });
});

test("databases that share a file take turns, and lose no write", async () => {
  const adapter = memory();
  const sharing = await Promise.all([openIn(adapter), openIn(adapter), openIn(adapter)]);
  await sharing[0].insert("counters", "c", { count: 0 });
  const rounds = 50;
  const addOne = (db: (typeof sharing)[number]) =>
    db.transaction((tx) =>
      tx.update("counters", "c", { count: tx.get("counters", "c")!.count + 1 }),
    );
  await Promise.all(
    sharing.map(async (db) => {
      for (let round = 0; round < rounds; round++) await addOne(db);
    }),
  );
  for (const db of sharing) {
    expect(await db.get("counters", "c")).toEqual({ count: rounds * sharing.length });
  }

  await sharing[0].close();
  await expect(sharing[0].root()).rejects.toMatchObject({ code: "closed" });
  expect(await sharing[1].count("counters")).toBe(1);
});

test("a database that fails to open leaves its file to others", async () => {
  const adapter = memory();
  await expect(open("counters", { device: "", adapter })).rejects.toMatchObject({
    code: "invalid",
  });
  const db = await openIn(adapter);
  await db.insert("counters", "c", { count: 1 });
  expect(await db.count("counters")).toBe(1);
});
