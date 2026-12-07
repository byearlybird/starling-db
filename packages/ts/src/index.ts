// One database for every tab of an origin, with no tab in charge. The README's "In a browser"
// section says why the tabs pass the file between them.
// A tab keeps the file open until another tab asks for it. It then closes the file between two of
// its own calls, and takes it back the next time it is called.
// A Web Lock records which tab has the file, and frees it if that tab goes away.
// A BroadcastChannel carries "want" from a waiting tab to the tab that has the file.
import { Db } from "./starlingdb.js";
import type {
  Change,
  Changed,
  Collections,
  Found,
  Query,
  Scalar,
  ScalarField,
  Stamp,
  State,
  Tx,
  Untyped,
  Where,
  Write,
} from "./starlingdb.js";
import { load } from "./load";
import { memoryFile } from "./memory-file";
import { askSync } from "./sync";
import type { SyncReply, SyncRequest, SyncSession, Synced } from "./sync";

export { memoryFile } from "./memory-file";
export { answerSync } from "./sync";
export { generateSecret, sealed } from "./sealed";
export type { SealedDb } from "./sealed";
export type { SyncReply, SyncRequest, SyncSession, Synced } from "./sync";
export type {
  Change,
  Changed,
  Collections,
  DbError,
  ErrorCode,
  Found,
  Query,
  Stamp,
  State,
  SyncFile,
  Tx,
  Where,
  Write,
} from "./starlingdb.js";

/** `Db`, with every call waiting for this tab's turn with the file. See `Db` for what each does. */
export type SharedDb<Schema extends Collections<Schema> = Untyped> = {
  insert<C extends keyof Schema & string>(
    collection: C,
    id: string,
    values: Schema[C],
  ): Promise<void>;
  update<C extends keyof Schema & string>(
    collection: C,
    id: string,
    values: Partial<Schema[C]>,
  ): Promise<void>;
  delete(collection: keyof Schema & string, id: string): Promise<void>;
  get<C extends keyof Schema & string>(collection: C, id: string): Promise<Schema[C] | undefined>;
  state<C extends keyof Schema & string>(collection: C, id: string): Promise<State<Schema[C]>>;
  query<C extends keyof Schema & string>(
    collection: C,
    options?: Query<Schema[C]>,
  ): Promise<Found<Schema[C]>[]>;
  count<C extends keyof Schema & string>(
    collection: C,
    options?: Query<Schema[C]>,
  ): Promise<number>;
  countBy<C extends keyof Schema & string, F extends ScalarField<Schema[C]>>(
    collection: C,
    field: F,
    options?: { where?: Where<Schema[C]> },
  ): Promise<Map<Extract<Schema[C][F], Scalar> | undefined, number>>;
  /** The names of the collections anything was ever written to, in order. */
  collections(): Promise<string[]>;
  /** The stamp each field of the record was last written at. `undefined` if the record is missing or deleted. */
  stamps<C extends keyof Schema & string>(
    collection: C,
    id: string,
  ): Promise<Record<string, Stamp> | undefined>;
  /** The IDs of the collection's deleted records, in order, up to `limit` of them. `query` leaves these records out. */
  deletedIds<C extends keyof Schema & string>(collection: C, limit?: number): Promise<string[]>;
  root(): Promise<string | undefined>;
  /** Runs `run` with the file held for all of its reads and writes, so no other tab's calls come between them. `run` must not be async. */
  transaction<R>(run: (tx: Tx<Schema>) => R): Promise<R>;
  write(writes: Write<Schema>[]): Promise<void>;
  /** The database's whole file. Use it to save the database elsewhere, or to open it with `openInMemory(device, bytes)`. */
  toBytes(): Promise<Uint8Array<ArrayBuffer>>;
  sizeBytes(): Promise<number>;
  merge(changes: Change[]): Promise<Changed[]>;
  /** One record as `merge` takes it, in its text encoding. `undefined` if the database has never held the record. */
  change(collection: string, id: string): Promise<Change | undefined>;
  /** Every record as `merge` takes it, in key order. It reads the whole file. */
  changes(): Promise<Change[]>;
  /**
   * Syncs with another copy, such as a server's.
   * `exchange` takes each request to that copy and resolves to that copy's `answerSync` reply.
   * Returns `changed` and `same`. `changed` lists the records the replies changed here, so you can
   * read them again. `same` says whether the two copies ended with the same records. They do unless
   * one copy was written to during the sync.
   * A sync that fails partway needs no repair. Sync again.
   */
  sync(exchange: (request: SyncRequest) => Promise<SyncReply>): Promise<Synced>;
  /** The steps that `sync` is made of. Use them for a copy that answers, or for one that drives its own sync. See `Db`. */
  answerSync(request: SyncRequest): Promise<SyncReply>;
  askSync(): Promise<SyncSession>;
  finishSync(
    session: SyncSession,
    reply: SyncReply,
  ): Promise<{ changed: Changed[]; next: SyncRequest | "same" | "differ" }>;
  /** Reads everything in the file and checks it against its hashes. Rejects if the file is damaged. */
  verify(): Promise<void>;
  /** Gives up the file for good. Calls made after `close` reject. */
  close(): Promise<void>;
};

/** How long to wait for the file handle of a tab that has gone away. Browsers free the handle within a few milliseconds. */
const HANDLE_WAIT_MS = 2000;

/**
 * Opens the file's one handle, for the tab that has the lock.
 * A tab that closes or crashes while it has the file loses its lock before the browser frees its
 * handle. So the handle can still be taken for a moment after the lock is granted. This function
 * waits for the handle to be freed.
 */
async function fileHandle(file: FileSystemFileHandle): Promise<FileSystemSyncAccessHandle> {
  const giveUpAtMs = performance.now() + HANDLE_WAIT_MS;
  for (;;) {
    try {
      return await file.createSyncAccessHandle();
    } catch (error) {
      const taken = error instanceof DOMException && error.name === "NoModificationAllowedError";
      if (!taken || performance.now() > giveUpAtMs) throw error;
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  }
}

type Hold<Schema extends Collections<Schema>> =
  | { kind: "released" }
  /** `wanted` is set when another tab asks for the file during acquiring. That tab gets the file after the calls waiting here. */
  | { kind: "acquiring"; db: Promise<Db<Schema>>; wanted: boolean }
  | { kind: "held"; db: Db<Schema>; release: () => void }
  | { kind: "closed" };

/**
 * Opens the database in the OPFS file `name`, shared with every other tab that opens it.
 * `device` names this copy of the data in its writes, so pass the same value in every tab.
 * Must be called in a dedicated worker.
 */
export async function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  device: string,
): Promise<SharedDb<Schema>> {
  await load();
  const directory = await navigator.storage.getDirectory();
  const lockName = `starlingdb:${name}`;
  const channel = new BroadcastChannel(lockName);
  let hold: Hold<Schema> = { kind: "released" };

  // Runs as a task of its own, so it never runs between a call's start and its end.
  // `call` has no await between getting the database and using it.
  function handOver() {
    if (hold.kind !== "held") return;
    const { db, release } = hold;
    hold = { kind: "released" };
    try {
      db.close();
    } catch (error) {
      // Log rather than throw, because no call is waiting for this result.
      // No data is lost: every commit was written when it was made.
      console.error(`starlingdb: closing ${name} for another tab failed`, error);
    } finally {
      release();
    }
  }

  channel.onmessage = () => {
    if (hold.kind === "acquiring") hold.wanted = true;
    else handOver();
  };

  /** Resolves once this tab has the lock and the file open. The lock is kept until `release`. */
  function acquire(): Promise<Db<Schema>> {
    channel.postMessage("want");
    return new Promise((opened, failed) => {
      navigator.locks
        .request(lockName, async () => {
          if (hold.kind === "closed") throw new Error(`${name} was closed while waiting for it`);
          const file = await directory.getFileHandle(name, { create: true });
          const handle = await fileHandle(file);
          let db: Db<Schema>;
          try {
            db = new Db<Schema>(handle, device);
          } catch (error) {
            handle.close();
            throw error;
          }
          const wanted = hold.kind === "acquiring" && hold.wanted;
          await new Promise<void>((release) => {
            hold = { kind: "held", db, release };
            opened(db);
            // Hand over after the calls that were waiting for the file. They run before any new task.
            if (wanted) setTimeout(handOver);
          });
        })
        .catch((error: unknown) => {
          if (hold.kind === "acquiring") hold = { kind: "released" };
          failed(error);
        });
    });
  }

  async function call<R>(run: (db: Db<Schema>) => R): Promise<R> {
    if (hold.kind === "closed") throw new Error(`${name} is closed`);
    if (hold.kind === "released") hold = { kind: "acquiring", db: acquire(), wanted: false };
    const db = hold.kind === "held" ? hold.db : await hold.db;
    return run(db);
  }

  // Opens the file once now, so that a file that cannot be opened fails here and not on a later call.
  await call(() => {});

  return through(call, async () => {
    // Close after the calls already made, which are waiting for the file.
    if (hold.kind === "acquiring") await hold.db.catch(() => {});
    handOver();
    hold = { kind: "closed" };
    channel.close();
  });
}

/**
 * Opens a database in memory. It is gone when closed or when the page closes.
 * Use it for tests, demos and copies that need not last.
 * It starts empty, or from `bytes`: the bytes of a database's file, or of `toBytes`.
 * It belongs to this tab alone and needs no OPFS, so it also works outside a worker.
 */
export async function openInMemory<Schema extends Collections<Schema> = Untyped>(
  device: string,
  bytes?: Uint8Array,
): Promise<SharedDb<Schema>> {
  await load();
  let db: Db<Schema> | undefined = new Db<Schema>(memoryFile(bytes), device);
  async function call<R>(run: (db: Db<Schema>) => R): Promise<R> {
    if (!db) throw new Error("the database in memory is closed");
    return run(db);
  }
  return through(call, async () => {
    db?.close();
    db = undefined;
  });
}

function through<Schema extends Collections<Schema>>(
  call: <R>(run: (db: Db<Schema>) => R) => Promise<R>,
  close: () => Promise<void>,
): SharedDb<Schema> {
  return {
    sync: (exchange) => askSync(call, exchange),
    answerSync: (request) => call((db) => db.answerSync(request)),
    askSync: () => call((db) => db.askSync()),
    finishSync: (session, reply) => call((db) => db.finishSync(session, reply)),
    insert: (collection, id, values) => call((db) => db.insert(collection, id, values)),
    update: (collection, id, values) => call((db) => db.update(collection, id, values)),
    delete: (collection, id) => call((db) => db.delete(collection, id)),
    get: (collection, id) => call((db) => db.get(collection, id)),
    state: (collection, id) => call((db) => db.state(collection, id)),
    query: (collection, options) => call((db) => db.query(collection, options)),
    count: (collection, options) => call((db) => db.count(collection, options)),
    countBy: (collection, field, options) => call((db) => db.countBy(collection, field, options)),
    collections: () => call((db) => db.collections()),
    stamps: (collection, id) => call((db) => db.stamps(collection, id)),
    deletedIds: (collection, limit) => call((db) => db.deletedIds(collection, limit)),
    root: () => call((db) => db.root()),
    transaction: (run) => call((db) => db.transaction(run)),
    write: (writes) => call((db) => db.write(writes)),
    toBytes: () => call((db) => db.toBytes()),
    sizeBytes: () => call((db) => db.sizeBytes()),
    merge: (changes) => call((db) => db.merge(changes)),
    change: (collection, id) => call((db) => db.change(collection, id)),
    changes: () => call((db) => db.changes()),
    verify: () => call((db) => db.verify()),
    close,
  };
}
