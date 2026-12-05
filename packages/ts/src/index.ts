// One database for every tab of an origin, with no tab in charge. Browsers give out one
// synchronous handle on an OPFS file at a time, so the tabs pass the file between them: a tab
// keeps it open until another asks, closes it between two of its own calls, and takes it back the
// next time it is called. Every call returns a promise because getting the file back is
// asynchronous; inside `transaction`, `tx` is synchronous as ever.
//
//   const db = await open<{ todos: Todo }>("app.starling", "laptop");   // in a dedicated worker
//   await db.insert("todos", "t1", { title: "Buy milk", done: false });
//   await db.transaction((tx) => tx.update("todos", "t1", { done: !tx.get("todos", "t1")?.done }));
//
// `openInMemory` gives the same calls on a database in memory, for tests and demos.
//
// A Web Lock says who has the file, and frees it if its tab goes away. A BroadcastChannel carries
// "want" from a tab that is waiting to the tab that holds it.
import init, { Db } from "./starlingdb.js";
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
import { memoryFile } from "./memory-file";
import { askSync } from "./sync";
import type { SyncReply, SyncRequest, SyncSession, Synced } from "./sync";

export { memoryFile } from "./memory-file";
export { answerSync } from "./sync";
export { generateSecret, sealed } from "./sealed";
export type { SealedDb } from "./sealed";
export type { SyncReply, SyncRequest, SyncSession, Synced } from "./sync";
export type { Change, Changed, Collections, Found, Query, Stamp, State, SyncFile, Tx, Where, Write } from "./starlingdb.js";

/** `Db`, with every call waiting for this tab's turn with the file. See `Db` for what each does. */
export type SharedDb<Schema extends Collections<Schema> = Untyped> = {
  insert<C extends keyof Schema & string>(collection: C, id: string, values: Schema[C]): Promise<void>;
  update<C extends keyof Schema & string>(collection: C, id: string, values: Partial<Schema[C]>): Promise<void>;
  delete(collection: keyof Schema & string, id: string): Promise<void>;
  get<C extends keyof Schema & string>(collection: C, id: string): Promise<Schema[C] | undefined>;
  state<C extends keyof Schema & string>(collection: C, id: string): Promise<State<Schema[C]>>;
  query<C extends keyof Schema & string>(collection: C, options?: Query<Schema[C]>): Promise<Found<Schema[C]>[]>;
  count<C extends keyof Schema & string>(collection: C, options?: Query<Schema[C]>): Promise<number>;
  countBy<C extends keyof Schema & string, F extends ScalarField<Schema[C]>>(
    collection: C,
    field: F,
    where?: Where<Schema[C]>,
  ): Promise<Map<Extract<Schema[C][F], Scalar> | undefined, number>>;
  /** The names of the collections anything was ever written to, in order. */
  collections(): Promise<string[]>;
  /** The stamp each field of the record was last written at; `undefined` if the record is missing or deleted. */
  stamps<C extends keyof Schema & string>(collection: C, id: string): Promise<Record<string, Stamp> | undefined>;
  /** The IDs of the collection's deleted records, in order, up to `limit` of them. `query` leaves these out. */
  deletedIds<C extends keyof Schema & string>(collection: C, limit?: number): Promise<string[]>;
  root(): Promise<string | undefined>;
  /** `run` keeps the file for all of its reads and writes, so no other tab's calls come between them. It must not be async. */
  transaction<R>(run: (tx: Tx<Schema>) => R): Promise<R>;
  write(writes: Write<Schema>[]): Promise<void>;
  /** The database's whole file: to save elsewhere, or to open with `openInMemory(device, bytes)`. */
  toBytes(): Promise<Uint8Array<ArrayBuffer>>;
  sizeBytes(): Promise<number>;
  merge(changes: Change[]): Promise<Changed[]>;
  /** One record as `merge` takes it, in its text encoding; `undefined` if the database has never held it. */
  change(collection: string, id: string): Promise<Change | undefined>;
  /** Every record as `merge` takes it, in key order. It reads the whole file. */
  changes(): Promise<Change[]>;
  /**
   * Syncs with another copy, such as a server's. `exchange` takes each request to that copy and
   * resolves to its `answerSync`. Returns `changed`, the records the answers changed here, to read
   * again, and `same`, whether the two copies ended with the same records.
   *
   * They do, unless one was written to meanwhile: those writes go with the next sync. Neither copy
   * remembers the other, so a sync that fails partway needs no repair: sync again. Each request
   * and answer takes at most 512 KB of JSON, but for a record larger than that, which travels alone.
   */
  sync(exchange: (request: SyncRequest) => Promise<SyncReply>): Promise<Synced>;
  /** The steps `sync` is made of, for a copy that answers, or one that drives its own sync. See `Db`. */
  answerSync(request: SyncRequest): Promise<SyncReply>;
  askSync(): Promise<SyncSession>;
  finishSync(session: SyncSession, reply: SyncReply): Promise<{ changed: Changed[]; next: SyncRequest | "same" | "differ" }>;
  /** Reads everything in the file and checks it against its hashes; rejects where the file is damaged. */
  verify(): Promise<void>;
  /** Gives up the file for good. Calls made after it reject. */
  close(): Promise<void>;
};

/** How long to wait for the handle of a tab that has gone away. Browsers free it within a few milliseconds. */
const HANDLE_WAIT_MS = 2000;

/**
 * The file's one handle, for the tab that has the lock. A tab that is closed or crashes while it
 * has the file loses its lock before the browser frees its handle, so the handle can be taken for
 * a moment after the lock is given: this waits for it.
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
  /** `wanted` is set by a tab that asked meanwhile: it gets the file after the calls waiting here. */
  | { kind: "acquiring"; db: Promise<Db<Schema>>; wanted: boolean }
  | { kind: "held"; db: Db<Schema>; release: () => void }
  | { kind: "closed" };

/**
 * Opens the database in the OPFS file `name`, shared with every other tab that opens it. `device`
 * names this copy of the data in its writes, so it is the same in every tab. Must be called in a
 * dedicated worker.
 */
export async function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  device: string,
): Promise<SharedDb<Schema>> {
  await init();
  const directory = await navigator.storage.getDirectory();
  const lockName = `starlingdb:${name}`;
  const channel = new BroadcastChannel(lockName);
  let hold: Hold<Schema> = { kind: "released" };

  // Runs as a task of its own, so never between a call's start and its end: `call` has no await
  // between getting the database and using it.
  function handOver() {
    if (hold.kind !== "held") return;
    const { db, release } = hold;
    hold = { kind: "released" };
    try {
      db.close();
    } catch (error) {
      // No call is waiting to be told. Every commit was written when it was made.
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
            // After the calls that were waiting for the file, which run before any new task.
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

  // Opens the file once now, so that a file that cannot be opened fails here.
  await call(() => {});

  return through(call, async () => {
    // After the calls already made, which are waiting for the file.
    if (hold.kind === "acquiring") await hold.db.catch(() => {});
    handOver();
    hold = { kind: "closed" };
    channel.close();
  });
}

/**
 * A database in memory, gone when closed or when the page is: for tests, demos and copies that
 * need not last. It starts empty, or as `bytes`, those of a database's file or `toBytes`. It is
 * this tab's alone, and needs no OPFS, so works outside a worker too.
 */
export async function openInMemory<Schema extends Collections<Schema> = Untyped>(
  device: string,
  bytes?: Uint8Array,
): Promise<SharedDb<Schema>> {
  await init();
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

/** `SharedDb`, with each call made through `call`, which has the database to make it on. */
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
    countBy: (collection, field, where) => call((db) => db.countBy(collection, field, where)),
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
