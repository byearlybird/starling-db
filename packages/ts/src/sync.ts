// Syncing a device with the copy it syncs with, such as a server's. The rules are the database's
// own (`sync.rs` of the crate): `Db.answerSync` on the copy that answers, and `Db.askSync` and
// `Db.finishSync` on the one that asks. This file joins the two halves of asking across the wait
// for an answer. A device calls it as `db.sync` (index.ts).
import type { Changed, Db, SyncReply, SyncRequest } from "./starlingdb.js";

export type { SyncReply, SyncRequest } from "./starlingdb.js";

/** `db.answerSync(request)`: answers a device's request on the copy it syncs with. */
export function answerSync(db: Db<any>, request: SyncRequest): SyncReply {
  return db.answerSync(request);
}

/** How many requests one sync makes before leaving the rest to the next. */
const SYNC_ROUNDS = 4;

/**
 * Syncs the database `call` reaches with the copy `exchange` reaches, and returns the records the
 * answers changed. `call` runs a function on the database with nothing else between its steps.
 */
export async function askSync<D extends Db<any>>(
  call: <R>(run: (db: D) => R) => Promise<R>,
  exchange: (request: SyncRequest) => Promise<SyncReply>,
): Promise<Changed[]> {
  const all = new Map<string, Changed>();
  let resend = false;
  for (let round = 0; round < SYNC_ROUNDS; round++) {
    const asked = await call((db) => db.askSync(resend));
    const reply = await exchange(asked.request);
    const { changed, synced } = await call((db) => db.finishSync(asked, reply));
    for (const record of changed) all.set(JSON.stringify([record.collection, record.id]), record);
    if (synced === "same") break;
    if (synced === "written") continue;
    if (resend) throw new Error("the two copies still differ after each sent the other every record");
    resend = true;
  }
  return [...all.values()];
}
