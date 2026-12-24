// The Merging and Files pages show the regions of this file. `bun run --filter docs check` checks their types.
import { memory, open, sync } from "@starlingdb/core";
import type { SharedDb, SyncReply, SyncRequest } from "@starlingdb/core";

type Todo = { title: string; done: boolean };
declare function refresh(collection: string, id: string): void;

// #region opens
// A file in the browser, shared by every tab of your app.
// Works only in a dedicated worker.
const shared = await open<{ todos: Todo }>("app.starling", { device: "laptop" });

// In memory. Works anywhere, and is lost when the page closes.
const scratch = await open<{ todos: Todo }>("scratch", { device: "laptop", adapter: memory() });
// #endregion

// #region sync
// On the copy that asks. The function sends each request and resolves to its answer.
async function exchange(request: SyncRequest): Promise<SyncReply> {
  const response = await fetch("https://example.com/sync", {
    method: "POST",
    body: JSON.stringify(request),
  });
  if (!response.ok) throw new Error(`sync failed: ${response.status}`);
  return response.json();
}
// `onChange` hears which records each answer changed on this copy. Show those again.
// `same` is false if either copy was written to during the sync. Sync again to send the rest.
const { same } = await sync(shared, exchange, {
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
  device: "laptop",
  adapter: memory({ copy: bytes }),
});
// #endregion

// #region verify
await shared.use((db) => db.verify()); // rejects with the location of the damage, if there is any
await shared.close();
// #endregion

export { scratch, answer, copy, same };
