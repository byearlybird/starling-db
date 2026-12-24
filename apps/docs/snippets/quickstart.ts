// The TypeScript quickstart shows the regions of this file. `bun run --filter docs check` checks their types.
// #region open
import { open } from "@starlingdb/core";

type Todo = { title: string; done: boolean; due?: string };

// "app.starling" is the file name. "laptop" names this copy of the data in its writes.
// A real app makes a name once for each device, stores it, and passes it on every open.
const shared = await open<{ todos: Todo }>("app.starling", { device: "laptop" });
// #endregion

// #region write
const id = crypto.randomUUID(); // a random ID, so no other copy creates the same one
await shared.use((db) => {
  db.insert("todos", id, { title: "Buy milk", done: false, due: "2026-12-01" });
  db.insert("todos", crypto.randomUUID(), { title: "Ship the release", done: false });
  db.update("todos", id, { done: true }); // changes only `done`
});
// #endregion

// #region read
const todo = await shared.use((db) => db.get("todos", id)); // Todo | undefined
const notDone = await shared.use((db) =>
  db.query("todos", { where: { done: false }, orderBy: { title: "asc" } }),
);
for (const { id, values } of notDone) console.log(id, values.title);
// #endregion

// #region merge
import { memory, sync } from "@starlingdb/core";

const phone = await open<{ todos: Todo }>("phone", { device: "phone", adapter: memory() });
// The phone asks, and this copy answers each request.
const { same } = await sync(phone, (request) => shared.use((db) => db.answerSync(request)));

console.log(same); // true, because both copies hold the same records
// #endregion

export { todo };
