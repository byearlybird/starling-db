// Runs a sync on a database that is reached one call at a time, with a wait for each answer between
// calls. Each step runs on whichever `Db` the tab holds then: another tab may take the file between
// steps, and this tab opens it again after. The rules of the sync, its rounds included, live in the
// crate, in `sync.rs`: this file only waits.
import type { Engine, Syncer } from "./engine";
import type { SyncReply, SyncRequest, Synced } from "./starlingdb.js";

export type { SyncReply, SyncRequest, Synced } from "./starlingdb.js";

/**
 * Syncs the database that `call` reaches with the copy that `exchange` reaches.
 * Returns the records the answers changed, and whether the copies ended the same.
 * `call` runs a function on the database with nothing else between its steps.
 */
export async function syncStepwise<D extends Engine<any>>(
  call: <R>(run: (db: D) => R) => Promise<R>,
  exchange: (request: SyncRequest) => Promise<SyncReply>,
): Promise<Synced> {
  const syncer: Syncer = await call((db) => db.startSync());
  try {
    for (;;) {
      const reply = await exchange(syncer.request());
      const synced = await call((db) => db.syncStep(syncer, reply));
      if (synced) return synced;
    }
  } finally {
    syncer.free();
  }
}
