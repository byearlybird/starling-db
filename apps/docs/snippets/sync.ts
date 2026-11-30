// The TypeScript code of the Merging and Files pages, type-checked by `bun run --filter docs check`.
import { open, openInMemory } from "starlingdb";
import type { SharedDb } from "starlingdb";
import type { Change } from "starlingdb/wasm";

type Todo = { title: string; done: boolean };
declare function send(changes: Change[]): Promise<void>;
declare function refresh(collection: string, id: string): void;

// #region opens
// A file in the browser, shared by every tab of your app.
// Works only in a dedicated worker.
const db = await open<{ todos: Todo }>("app.starling", "laptop");

// In memory. Works anywhere, and is lost when the page closes.
const scratch = await openInMemory<{ todos: Todo }>("laptop");
// #endregion

// #region send
// On the laptop: get the changes the phone has not received yet.
const changes = await db.changesSinceBookmark("phone");
await send(changes); // plain JSON: send it any way you like
await db.bookmark("phone"); // after the phone has received them
// #endregion

// #region receive
// On the phone: merge the changes, then update what the user sees.
async function receive(phone: SharedDb<{ todos: Todo }>, changes: Change[]) {
  const changed = await phone.merge(changes);
  for (const { collection, id } of changed) refresh(collection, id);
}
// #endregion

// #region resend
async function sendEverything(theirRoot: string | undefined) {
  if ((await db.root()) === theirRoot) return; // both hold the same records
  await db.forgetBookmark("phone");
  await send(await db.changesSinceBookmark("phone")); // now every record
}
// #endregion

// #region bytes
const bytes = await db.toBytes(); // the whole database file
const copy = await openInMemory<{ todos: Todo }>("laptop", bytes);
// #endregion

// #region verify
await db.verify(); // rejects with the location of the damage, if there is any
await db.close();
// #endregion

export { scratch, receive, sendEverything, copy };
