// Runs a sync, with a wait for each answer between its steps. The rules of the sync live in the
// crate, in `sync.rs`: this file only waits.
import type { Changed, Syncer, SyncReply, SyncRequest } from "./starling-db.js";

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
 * Takes a request to the other copy, and gives back that copy's `answerSync` reply. How they travel
 * is up to you: both are plain JSON.
 */
export type Exchange = (request: SyncRequest) => SyncReply | Promise<SyncReply>;

type Step = { changed: Changed[]; same?: boolean };

// The calls may return promises, so that an app can wrap a `Db` whose file it shares, such as between tabs.
type Syncable = {
  startSync(): Syncer | Promise<Syncer>;
  syncStep(syncer: Syncer, reply: SyncReply): Step | Promise<Step>;
};

/**
 * Syncs `db` with another copy, such as a server's. `db` is a `Db`, or your own object with its
 * `startSync` and `syncStep`, which may return promises. Other calls may read and write `db` while
 * it waits. `options.onChange` hears which records the sync changes here. A sync that fails partway needs no repair: sync again. An error that `exchange`
 * or `onChange` throws ends the sync and reaches you as it is.
 *
 * @example
 * // With a copy in the same program. For one elsewhere, send `request` there and return its reply.
 * await sync(db, (request) => other.answerSync(request), {
 *   onChange: (changed) => refresh(changed),
 * });
 */
export async function sync(
  db: Syncable,
  exchange: Exchange,
  { onChange }: SyncCallOptions = {},
): Promise<Synced> {
  const syncer = await db.startSync();
  for (;;) {
    const reply = await exchange(syncer.request());
    const { changed, same } = await db.syncStep(syncer, reply);
    if (changed.length > 0) onChange?.(changed);
    if (same !== undefined) {
      // If the sync fails, the garbage collector frees it instead. After a crash in the engine, `free`
      // could throw too, and hide the crash.
      syncer.free();
      return { same };
    }
  }
}
