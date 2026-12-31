// The Records and queries page shows the regions of this file. `bun lint` checks their types.
import { open } from "@byearlybird/starling-db/web";
import type { DbError } from "@byearlybird/starling-db";

// #region schema
type Todo = { title: string; done: boolean; priority: number; due?: string; tags: string[] };
type List = { name: string };
type Order = {
  address: { city: string; country: string };
  items: { sku: string; quantity: number }[];
};

const db = await open<{ todos: Todo; lists: List; orders: Order }>("app.starling");
// #endregion

// #region use
db.insert("lists", "work", { name: "Work" });
const names = db.query("lists").map((list) => list.values.name);
// #endregion

// #region ids
db.insert("lists", crypto.randomUUID(), { name: "Groceries" });
db.insert("lists", "home", { name: "Home" });
// #endregion

// #region writes
const id = crypto.randomUUID();
db.insert("todos", id, { title: "Buy milk", done: false, priority: 2, tags: ["home"] });
db.update("todos", id, { done: true, due: "2026-12-01" });
db.delete("todos", id);
// #endregion

// #region errors
try {
  db.insert("lists", "home", { name: "Home" });
} catch (error) {
  // "exists": a live record has this ID. That is fine here, so carry on.
  if ((error as DbError).code !== "exists") throw error;
}
// #endregion

// #region transaction
db.transaction((tx) => {
  const todo = tx.get("todos", id);
  if (todo) tx.update("todos", id, { done: !todo.done });
});
// #endregion

// #region bulk
const toLoad: Todo[] = [
  { title: "Ship", done: false, priority: 3, tags: [] },
  { title: "Book flights", done: false, priority: 1, tags: ["home"] },
];
db.transaction((tx) => {
  for (const todo of toLoad) tx.insert("todos", crypto.randomUUID(), todo);
  tx.update("lists", "home", { name: "At home" });
});
// #endregion

// #region where
// A record must meet every condition in an object.
db.query("todos", { where: { done: false, priority: { gte: 2 } } });

db.query("todos", { where: { priority: { in: [1, 2] } } });
db.query("todos", { where: { title: { startsWith: "Buy" } } });
db.query("todos", { where: { tags: { contains: "home" } } });
// #endregion

// #region nested
// Not done, and either urgent or due soon.
db.query("todos", {
  where: { done: false, any: [{ priority: 3 }, { due: { lt: "2026-12-01" } }] },
});
// #endregion

// #region inside
db.query("orders", { where: { address: { where: { city: "Berlin" } } } });

// Orders with an item that is both this product and two or more of it.
db.query("orders", { where: { items: { contains: { sku: "mug", quantity: { gte: 2 } } } } });
// #endregion

// #region order
const query = { where: { done: false }, orderBy: { due: "desc" } } as const;
const secondPage = db.query("todos", { ...query, offset: 25, limit: 25 });
const total = db.count("todos", query); // all matches, ignoring offset and limit
// #endregion

export { names, secondPage, total };
