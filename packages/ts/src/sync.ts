// Runs a sync, with a wait for each answer between its steps. The rules of the sync live in the
// crate, in `sync.rs`: this file only waits.
import type { SharedDb } from "./index";
import type { Changed, Db, NotAsync, SyncReply, SyncRequest } from "./starlingdb.js";

export type SyncCallOptions = {
  /**
   * Called with the records that each reply changed here, so the app can read them again. They are
   * already saved, even if the sync then fails. A large sync calls it many times, and may list a
   * record more than once.
   */
  onChange?: (changed: Changed[]) => void;
};

/**
 * What `sync` resolves to. `same` says whether the two copies ended with the same records. They do
 * unless one copy was written to during the sync.
 */
export type Synced = { same: boolean };

/**
 * What a sync needs of a `Db`, whatever its schema. The sync doesn't call `close`. It is here to
 * refuse the `Db` that `use` lends, which is gone before the first answer.
 */
type Syncable = Pick<Db, "startSync" | "syncStep" | "close">;
type Use = <R>(run: (db: Pick<Db, "startSync" | "syncStep">) => NotAsync<R>) => Promise<R>;

/**
 * Syncs `db` with another copy, such as a server's. `db` is what `open` gives, or a `Db`.
 * `exchange` takes each request to the other copy and resolves to that copy's `answerSync` reply.
 * Other calls may read and write `db` while it waits. `options.onChange` hears which records the
 * sync changes here. A sync that fails partway needs no repair: sync again. An error that `exchange`
 * or `onChange` throws ends the sync and reaches you as it is.
 *
 * @example
 * await sync(shared, httpExchange("/sync"), { onChange: (changed) => refresh(changed) });
 */
export async function sync(
  db: SharedDb<any> | Syncable,
  exchange: (request: SyncRequest) => Promise<SyncReply>,
  { onChange }: SyncCallOptions = {},
): Promise<Synced> {
  // Each step of a `SharedDb` has a `use` of its own, so another tab may take the file between them.
  const use: Use = "use" in db ? db.use : async (run) => run(db);
  const syncer = await use((db) => db.startSync());
  try {
    for (;;) {
      const reply = await exchange(syncer.request());
      const { changed, same } = await use((db) => db.syncStep(syncer, reply));
      if (changed.length > 0) onChange?.(changed);
      if (same !== undefined) return { same };
    }
  } finally {
    syncer.free();
  }
}
