// The Merging and Files pages show the regions of this file. `bun lint` checks their types.
import { openMemory, sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/web";
import type { Db, Exchange, SyncReply, SyncRequest } from "@byearlybird/starling-db";

type Todo = { title: string; done: boolean };
declare const sendToOther: Exchange; // your own: sends the request, returns the reply
declare function refresh(collection: string, id: string): void;

// #region opens
// A file in the browser. Works only in a dedicated worker.
const db = await open<{ todos: Todo }>("app.starling");

// In memory. Works anywhere, and is lost when the page closes.
const scratch = await openMemory<{ todos: Todo }>();
// #endregion

// #region sync
// On the copy that asks.
// `onChange` hears which records each answer changed on this copy. Show those again.
// `same` is false if either copy was written to during the sync. Sync again to send the rest.
const { same } = await sync(db, sendToOther, {
  onChange(changed) {
    for (const { collection, id } of changed) refresh(collection, id);
  },
});
// #endregion

// #region answer
// On the copy that answers: pass it each request that arrives, and send back what it returns.
function answer(db: Db<{ todos: Todo }>, request: SyncRequest): SyncReply {
  return db.answerSync(request);
}
// #endregion

// #region bytes
const bytes = db.toBytes(); // the whole database file
const copy = await openMemory<{ todos: Todo }>({ bytes });
// #endregion

// #region verify
db.verify(); // throws with the location of the damage, if there is any
db.close();
// #endregion

export { scratch, answer, copy, same };
