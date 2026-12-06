// The TypeScript quickstart shows the regions of this file. `pnpm --filter docs check` checks their types.
// #region open
import { open } from "@starlingdb/core";

type Todo = { title: string; done: boolean; due?: string };

// "app.starling" is the file name. "laptop" is the device name of this copy.
const db = await open<{ todos: Todo }>("app.starling", "laptop");
// #endregion

// #region write
const id = crypto.randomUUID(); // a random ID, so no other copy creates the same one
await db.insert("todos", id, { title: "Buy milk", done: false, due: "2026-12-01" });
await db.insert("todos", crypto.randomUUID(), { title: "Ship the release", done: false });
await db.update("todos", id, { done: true }); // changes only `done`
// #endregion

// #region read
const todo = await db.get("todos", id); // Todo | undefined
const notDone = await db.query("todos", { where: { done: false }, orderBy: { field: "title" } });
for (const { id, values } of notDone) console.log(id, values.title);
// #endregion

// #region merge
import { openInMemory } from "@starlingdb/core";

const phone = await openInMemory<{ todos: Todo }>("phone");
// The phone asks, and this copy answers each request.
await phone.sync((request) => db.answerSync(request));

console.log((await phone.root()) === (await db.root())); // true, because both copies hold the same records
// #endregion

export { todo };
