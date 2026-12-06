// Joins the asking steps, `Db.askSync` and `Db.finishSync`, across the waits for each answer.
// The sync rules live in the crate, in `sync.rs`.
import type { Changed, Db, SyncReply, SyncRequest, SyncSession } from "./starlingdb.js";

export type { SyncReply, SyncRequest, SyncSession } from "./starlingdb.js";

export function answerSync(db: Db<any>, request: SyncRequest): SyncReply {
  return db.answerSync(request);
}

/** How many times one sync compares the two copies before it leaves the rest to the next sync. */
const SYNC_ROUNDS = 4;

/** What `db.sync` did. `changed` lists the records the answers changed here. `same` says whether the two copies ended with the same records. */
export type Synced = { changed: Changed[]; same: boolean };

/**
 * Syncs the database that `call` reaches with the copy that `exchange` reaches.
 * Returns the records the answers changed, and whether the copies ended the same.
 * `call` runs a function on the database with nothing else between its steps.
 */
export async function askSync<D extends Db<any>>(
  call: <R>(run: (db: D) => R) => Promise<R>,
  exchange: (request: SyncRequest) => Promise<SyncReply>,
): Promise<Synced> {
  const all = new Map<string, Changed>();
  for (let round = 0; round < SYNC_ROUNDS; round++) {
    const session: SyncSession = await call((db) => db.askSync());
    try {
      let request = session.request();
      for (;;) {
        const reply = await exchange(request);
        const { changed, next } = await call((db) => db.finishSync(session, reply));
        for (const record of changed)
          all.set(JSON.stringify([record.collection, record.id]), record);
        if (next === "same") return { changed: [...all.values()], same: true };
        if (next === "differ") break; // A copy was written to during the sync, so compare again.
        request = next;
      }
    } finally {
      session.free();
    }
  }
  return { changed: [...all.values()], same: false };
}
