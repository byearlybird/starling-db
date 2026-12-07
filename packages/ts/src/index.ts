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
import { sealed } from "./sealed";
import type { SealedDb } from "./sealed";
import { askSync } from "./sync";
import type { SyncReply, SyncRequest, SyncSession, Synced } from "./sync";

export { memoryFile } from "./memory-file";
// These three read a record's text. They work once a database has been opened.
export { recordDiff, recordFields, recordText } from "./starlingdb.js";
export { generateSecret } from "./sealed";
export type { SealedDb } from "./sealed";
export type { SyncReply, SyncRequest, SyncSession, Synced } from "./sync";
export type {
  Change,
  Changed,
  Collections,
  Conflict,
  DbError,
  ErrorCode,
  Found,
  Json,
  Merged,
  Order,
  Query,
  RecordChange,
  RecordDiff,
  RecordField,
  Scalar,
  ScalarField,
  Stamp,
  State,
  SyncFile,
  Tx,
  Untyped,
  Where,
  Write,
} from "./starlingdb.js";

/**
 * `Db`, with every call waiting for this tab's turn with the file. See `Db` for what each does and
 * throws. It has every call of `Db` except `mergeFrom`, `diff` and `conflicts`, which take a second
 * open database. A call rejects where the same call on `Db` throws.
 */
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
  /** How many of the collection's records are deleted. */
  deletedCount(collection: keyof Schema & string): Promise<number>;
  root(): Promise<string | undefined>;
  /** Runs `run` with the file held for all of its reads and writes, so no other tab's calls come between them. `run` must not be async. */
  transaction<R>(run: (tx: Tx<Schema>) => R): Promise<R>;
  write(writes: Write<Schema>[]): Promise<void>;
  /** The database's whole file. Use it to save the database elsewhere, or to open it with `openInMemory({ device, bytes })`. */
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

/** What `open` and `openInMemory` both take. */
export type DeviceOptions = {
  /**
   * The name of this copy of the data, which stamps its writes. It must be unique to this copy, and
   * the same on every open: make it once, such as with `crypto.randomUUID()`, and store it. Every
   * tab of one browser shares one copy, so they pass the same name. It must not be empty or hold
   * whitespace.
   */
  device: string;
  /**
   * Seals what this database syncs, so that the server cannot read it. It is 32 bytes, from
   * `generateSecret`, and the same on all of the user's devices. With it, `sync` sends sealed
   * records, and the separate sync steps are left out. See the README's "Syncing end-to-end
   * encrypted".
   */
  secret?: Uint8Array;
};

/** What `open` takes. */
export type OpenOptions = DeviceOptions;

/** What `openInMemory` takes. */
export type OpenInMemoryOptions = DeviceOptions & {
  /** The bytes of a database's file, or of `toBytes`, to start from. When left out, it starts empty. */
  bytes?: Uint8Array;
};

/**
 * Opens the database in the OPFS file `name`, shared with every other tab that opens it.
 * Must be called in a dedicated worker.
 *
 * With a `secret`, the records that sync are kept sealed in a second file, `<name>.sealed`.
 *
 * @throws {DbError} "damaged" if the file is not a database, and "invalid" if `device` is not a
 * device name.
 * @example
 * type Todo = { title: string; done: boolean };
 * const db = await open<{ todos: Todo }>("app.starling", { device });
 * await db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
 */
export function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  options: OpenOptions & { secret?: undefined },
): Promise<SharedDb<Schema>>;
export function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  options: OpenOptions & { secret: Uint8Array },
): Promise<SealedDb<Schema>>;
export function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  options: OpenOptions,
): Promise<SharedDb<Schema> | SealedDb<Schema>>;
export async function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  options: OpenOptions,
): Promise<SharedDb<Schema> | SealedDb<Schema>> {
  const { device, secret } = checked(options, "open(name, { device })");
  const app = await openFile<Schema>(name, device);
  if (!secret) return app;
  try {
    return await sealed(app, await openFile(`${name}.sealed`, device), secret);
  } catch (error) {
    await app.close();
    throw error;
  }
}

/** Gives a clear error to a caller that still passes the device name as a bare string. */
function checked<O extends DeviceOptions>(options: O, shape: string): O {
  if (typeof options !== "object" || options === null || typeof options.device !== "string") {
    throw new TypeError(`pass the device name in an options object: ${shape}`);
  }
  // Checked before any file is opened, so a bad secret leaves no file behind.
  if (options.secret !== undefined && options.secret.length !== 32) {
    throw new Error("a secret is 32 bytes: see generateSecret");
  }
  return options;
}

async function openFile<Schema extends Collections<Schema> = Untyped>(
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
 *
 * @throws {DbError} "damaged" if `bytes` is not a database, and "invalid" if `device` is not a
 * device name.
 * @example
 * const db = await openInMemory({ device: "test" });
 */
export function openInMemory<Schema extends Collections<Schema> = Untyped>(
  options: OpenInMemoryOptions & { secret?: undefined },
): Promise<SharedDb<Schema>>;
export function openInMemory<Schema extends Collections<Schema> = Untyped>(
  options: OpenInMemoryOptions & { secret: Uint8Array },
): Promise<SealedDb<Schema>>;
export function openInMemory<Schema extends Collections<Schema> = Untyped>(
  options: OpenInMemoryOptions,
): Promise<SharedDb<Schema> | SealedDb<Schema>>;
export async function openInMemory<Schema extends Collections<Schema> = Untyped>(
  options: OpenInMemoryOptions,
): Promise<SharedDb<Schema> | SealedDb<Schema>> {
  const { device, bytes, secret } = checked(options, "openInMemory({ device })");
  const app = await openMemory<Schema>(device, bytes);
  if (!secret) return app;
  try {
    return await sealed(app, await openMemory(device), secret);
  } catch (error) {
    await app.close();
    throw error;
  }
}

async function openMemory<Schema extends Collections<Schema> = Untyped>(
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
    deletedCount: (collection) => call((db) => db.deletedCount(collection)),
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
