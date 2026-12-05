// The code of the TypeScript "Records and queries" page, type-checked by `bun run --filter docs check`.
import { open } from "@starlingdb/core";

// #region schema
type Todo = { title: string; done: boolean; priority: number; due?: string; tags: string[] };
type List = { name: string };

const db = await open<{ todos: Todo; lists: List }>("app.starling", "laptop");
// #endregion

// #region ids
// A random ID for an ordinary record.
await db.insert("lists", crypto.randomUUID(), { name: "Groceries" });

// A fixed ID for a record that every copy must share.
await db.insert("lists", "home", { name: "Home" });
// #endregion

// #region writes
const id = crypto.randomUUID();
await db.insert("todos", id, { title: "Buy milk", done: false, priority: 2, tags: ["home"] });
await db.update("todos", id, { done: true, due: "2026-12-01" });
await db.delete("todos", id);
// #endregion

// #region state
await db.get("todos", id); // undefined, because the record was deleted
await db.state("todos", id); // { kind: "deleted" }
// #endregion

// #region transaction
function toggleDone(id: string) {
  return db.transaction((tx) => {
    const todo = tx.get("todos", id);
    if (todo) tx.update("todos", id, { done: !todo.done });
    return todo?.done;
  });
}
// #endregion

// #region bulk
await db.write([
  { op: "insert", collection: "todos", id: crypto.randomUUID(), values: { title: "Ship", done: false, priority: 3, tags: [] } },
  { op: "insert", collection: "todos", id: crypto.randomUUID(), values: { title: "Book flights", done: false, priority: 1, tags: ["home"] } },
  { op: "update", collection: "lists", id: "home", values: { name: "At home" } },
]);
// #endregion

// #region where
// A record must meet every condition in an object.
await db.query("todos", { where: { done: false, priority: { gte: 2 } } });

// With an array, a record must match at least one of the objects.
await db.query("todos", { where: [{ priority: 3 }, { done: false, due: { lt: "2026-12-01" } }] });

await db.query("todos", { where: { priority: { in: [1, 2] } } });
await db.query("todos", { where: { done: { not: true } } });
await db.query("todos", { where: { title: { startsWith: "Buy" } } });
await db.query("todos", { where: { title: { includes: "milk" } } });
await db.query("todos", { where: { tags: { contains: "home" } } });
// #endregion

// #region nested
// Not done, and either urgent or due soon.
await db.query("todos", { where: { done: false, any: [{ priority: 3 }, { due: { lt: "2026-12-01" } }] } });

// `all` holds conditions that one object cannot, such as two `any`s.
await db.query("todos", {
  where: {
    all: [
      { any: [{ priority: 3 }, { due: { lt: "2026-12-01" } }] },
      { any: [{ tags: { contains: "home" } }, { title: { startsWith: "Buy" } }] },
    ],
  },
});
// #endregion

// #region order
const query = { where: { done: false }, orderBy: { field: "due", direction: "desc" } } as const;
const secondPage = await db.query("todos", { ...query, offset: 25, limit: 25 });
const total = await db.count("todos", query); // all matches, ignoring offset and limit

await db.query("todos", { orderBy: [{ field: "priority", direction: "desc" }, { field: "due" }] });
// #endregion

// #region countBy
const byPriority = await db.countBy("todos", "priority", { done: false }); // Map { 1 => 1, 3 => 1 }
// #endregion

export { toggleDone, secondPage, total, byPriority };
