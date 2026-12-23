// Runs a sync on a database that is reached one call at a time, with a wait for each answer between
// calls. Each step runs on whichever `Db` the tab holds then: another tab may take the file between
// steps, and this tab opens it again after. The rules of the sync live in the crate, in
// `sync.rs`: this file only waits.
import type {
  Changed,
  Collections,
  Db,
  SyncCallOptions,
  SyncReply,
  SyncRequest,
  Synced,
  Untyped,
} from "./starlingdb.js";

export type { SyncCallOptions, SyncReply, SyncRequest, Synced } from "./starlingdb.js";

/** One sync on the asking copy, from `startSync` to the `syncStep` that ends it. */
type Syncer = {
  /** The request to send now. */
  request(): SyncRequest;
  free(): void;
};

/** `Db` with the calls that a sync is made of. The public types leave them out: an app calls `sync`. */
export type Engine<Schema extends Collections<Schema> = Untyped> = Db<Schema> & {
  /** Starts a sync that the caller drives one step at a time. */
  startSync(): Syncer;
  /**
   * Merges in the answer to `syncer.request()`, and returns the records it changed here. While
   * there is no `same`, there is more to do: send `syncer.request()` again.
   */
  syncStep(syncer: Syncer, reply: SyncReply): { changed: Changed[]; same?: boolean };
};

/** Gives `db` with its sync calls, which it always has. */
export function engine<Schema extends Collections<Schema>>(db: Db<Schema>): Engine<Schema> {
  return db as Engine<Schema>;
}

/**
 * Syncs the database that `call` reaches with the copy that `exchange` reaches.
 * Tells `onChange` of the records each answer changed. Returns whether the copies ended the same.
 * `call` runs a function on the database with nothing else between its steps.
 */
export async function syncStepwise<D extends Engine<any>>(
  call: <R>(run: (db: D) => R) => Promise<R>,
  exchange: (request: SyncRequest) => Promise<SyncReply>,
  { onChange }: SyncCallOptions = {},
): Promise<Synced> {
  const syncer: Syncer = await call((db) => db.startSync());
  try {
    for (;;) {
      const reply = await exchange(syncer.request());
      const { changed, same } = await call((db) => db.syncStep(syncer, reply));
      if (changed.length > 0) onChange?.(changed);
      if (same !== undefined) return { same };
    }
  } finally {
    syncer.free();
  }
}
