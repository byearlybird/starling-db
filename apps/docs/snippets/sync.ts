// The Merging and Files pages show the regions of this file. `bun lint` checks their types.
import { memory, open, sync } from "@byearlybird/starling-db";
import type { Exchange, SharedDb, SyncReply, SyncRequest } from "@byearlybird/starling-db";

type Todo = { title: string; done: boolean };
declare const sendToOther: Exchange; // your own: sends the request, returns the reply
declare function refresh(collection: string, id: string): void;

// #region opens
// A file in the browser, shared by every tab of your app.
// Works only in a dedicated worker.
const shared = await open<{ todos: Todo }>("app.starling");

// In memory. Works anywhere, and is lost when the page closes.
const scratch = await open<{ todos: Todo }>("scratch", { adapter: memory() });
// #endregion

// #region sync
// On the copy that asks.
// `onChange` hears which records each answer changed on this copy. Show those again.
// `same` is false if either copy was written to during the sync. Sync again to send the rest.
const { same } = await sync(shared, sendToOther, {
  onChange(changed) {
    for (const { collection, id } of changed) refresh(collection, id);
  },
});
// #endregion

// #region answer
// On the copy that answers: pass it each request that arrives, and send back what it returns.
async function answer(other: SharedDb<{ todos: Todo }>, request: SyncRequest): Promise<SyncReply> {
  return other.use((db) => db.answerSync(request));
}
// #endregion

// #region bytes
const bytes = await shared.use((db) => db.toBytes()); // the whole database file
const copy = await open<{ todos: Todo }>("copy", {
  adapter: memory({ copy: bytes }),
});
// #endregion

// #region verify
await shared.use((db) => db.verify()); // rejects with the location of the damage, if there is any
await shared.close();
// #endregion

export { scratch, answer, copy, same };
