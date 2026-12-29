// The TypeScript quickstart shows the regions of this file. `bun lint` checks their types.
// #region open
import { open } from "@byearlybird/starling-db/web";

type Todo = { title: string; done: boolean; due?: string };

const db = await open<{ todos: Todo }>("app.starling");
// #endregion

// #region write
const id = crypto.randomUUID(); // a random ID, so no other copy creates the same one
db.insert("todos", id, { title: "Buy milk", done: false, due: "2026-12-01" });
db.insert("todos", crypto.randomUUID(), { title: "Ship the release", done: false });
db.update("todos", id, { done: true }); // changes only `done`
// #endregion

// #region read
const todo = db.get("todos", id); // Todo | undefined
const notDone = db.query("todos", { where: { done: false }, orderBy: { title: "asc" } });
for (const { id, values } of notDone) console.log(id, values.title);
// #endregion

// #region merge
import { openMemory, sync } from "@byearlybird/starling-db";

const phone = await openMemory<{ todos: Todo }>();
// The phone asks, and this copy answers each request.
const { same } = await sync(phone, (request) => db.answerSync(request));

console.log(same); // true, because both copies hold the same records
// #endregion

export { todo };
