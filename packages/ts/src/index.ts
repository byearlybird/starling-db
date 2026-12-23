// One database for everyone who opens its file, such as every tab of an origin.
// A database keeps the file open until someone else asks its adapter for it. It then closes the
// file between two of its own calls, and takes it back the next time it is called.
import { Db } from "./starlingdb.js";
import type {
  Collections,
  Found,
  NotAsync,
  Query,
  Scalar,
  ScalarField,
  Stamp,
  State,
  SyncCallOptions,
  Synced,
  SyncFile,
  Tx,
  Untyped,
  Where,
} from "./starlingdb.js";
import type { FileAdapter } from "./adapter";
import { dbError } from "./error";
import { load } from "./load";
import { opfs } from "./opfs";
import { engine, syncStepwise } from "./sync";
import type { Engine, SyncReply, SyncRequest } from "./sync";

export type { FileAdapter } from "./adapter";
export { memory } from "./memory";
export { memoryFile } from "./memory-file";
export { opfs } from "./opfs";
// These read a record's text. They work once a database has been opened.
export { recordDiff, recordFields } from "./starlingdb.js";
export type { SyncReply, SyncRequest } from "./sync";
export type {
  Change,
  Changed,
  Collections,
  Conflict,
  DbError,
  ErrorCode,
  Found,
  Json,
  JsonLike,
  NotAsync,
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
  SyncCallOptions,
  Synced,
  Tx,
  Untyped,
  Where,
} from "./starlingdb.js";

/**
 * A database that `open` gives. It has every call of `Db`, and each returns a promise. A call
 * rejects where the same call on `Db` throws. Each call waits for its turn with the file, which
 * others may share, such as the app's other tabs. It leaves out `diff` and `conflicts`, which take
 * a second open database.
 *
 * @example
 * type Todo = { title: string; done: boolean };
 * const db = await open<{ todos: Todo }>("app.starling", { device });
 * await db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
 * const notDone = await db.query("todos", { where: { done: false } });
 */
export type SharedDb<Schema extends Collections<Schema> = Untyped> = {
  /**
   * Creates a record. Its values must be JSON: a `Date`, `Map`, `Set`, `NaN` or function is
   * refused with "invalid".
   *
   * @throws {DbError} "exists" if a live record has the ID, and "deleted" if a deleted one has it.
   * @example
   * await db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
   */
  insert<C extends keyof Schema & string>(
    collection: C,
    id: string,
    values: Schema[C],
  ): Promise<void>;
  /**
   * Sets some fields of a live record. It leaves the other fields alone. A field set to
   * `undefined` is left alone too: to clear a field, set it to `null`.
   *
   * @throws {DbError} "not-found" if no record has ever had the ID, and "deleted" if the record is
   * deleted.
   * @example
   * await db.update("todos", id, { done: true });
   */
  update<C extends keyof Schema & string>(
    collection: C,
    id: string,
    values: Partial<Schema[C]>,
  ): Promise<void>;
  /**
   * Deletes a record and retires its ID, so that no record can use the ID again, on any copy.
   * Deleting a record that is already deleted does nothing.
   *
   * @throws {DbError} "not-found" if no record has ever had the ID.
   * @example
   * await db.delete("todos", id);
   */
  delete(collection: keyof Schema & string, id: string): Promise<void>;
  /**
   * Resolves to the record's values, or `undefined` if the record is missing or deleted.
   *
   * @example
   * const todo = await db.get("todos", id); // Todo | undefined
   */
  get<C extends keyof Schema & string>(collection: C, id: string): Promise<Schema[C] | undefined>;
  /**
   * Says whether a record is live, deleted, or was never here. Only this tells the last two apart.
   *
   * @example
   * const { kind } = await db.state("todos", id); // "live", "deleted" or "absent"
   */
  state<C extends keyof Schema & string>(collection: C, id: string): Promise<State<Schema[C]>>;
  /**
   * Resolves to the matching live records, as `{ id, values }`. Without `options`, it gives every
   * record in ID order. It reads the whole collection, unless it has a `limit` and no `orderBy`.
   *
   * @throws {DbError} "invalid" if `options` is not a query.
   * @example
   * const page = await db.query("todos", {
   *   where: { done: false },
   *   orderBy: { title: "asc" },
   *   limit: 20,
   * });
   */
  query<C extends keyof Schema & string>(
    collection: C,
    options?: Query<Schema[C]>,
  ): Promise<Found<Schema[C]>[]>;
  /**
   * Resolves to how many records `query` would give for the same `options`, without their
   * `offset` and `limit`. This is the total that a paged table shows.
   *
   * @example
   * const total = await db.count("todos", { where: { done: false } });
   */
  count<C extends keyof Schema & string>(
    collection: C,
    options?: Query<Schema[C]>,
  ): Promise<number>;
  /**
   * Counts how many matching records hold each value of `field`. The key `undefined` counts
   * records that lack a scalar in that field.
   *
   * @example
   * const byDone = await db.countBy("todos", "done"); // Map { false => 3, true => 5 }
   */
  countBy<C extends keyof Schema & string, F extends ScalarField<Schema[C]>>(
    collection: C,
    field: F,
    options?: { where?: Where<Schema[C]> },
  ): Promise<Map<Extract<Schema[C][F], Scalar> | undefined, number>>;
  /**
   * The names of the collections anything was ever written to, in order. This is what the file
   * holds, which may be more than `Schema` names. A collection whose records are all deleted is
   * still listed.
   */
  collections(): Promise<string[]>;
  /**
   * The stamp each field of a live record was last written at. `undefined` if the record is
   * missing or deleted. In a merge, each field keeps the write with the later stamp.
   */
  stamps<C extends keyof Schema & string>(
    collection: C,
    id: string,
  ): Promise<Record<string, Stamp> | undefined>;
  /** The IDs of the collection's deleted records, in order, up to `limit` of them. `query` leaves these records out. */
  deletedIds<C extends keyof Schema & string>(collection: C, limit?: number): Promise<string[]>;
  /** How many of the collection's records are deleted. */
  deletedCount(collection: keyof Schema & string): Promise<number>;
  /**
   * The root hash, as 32 hex characters, or `undefined` when the database is empty. Two copies
   * have equal roots exactly when they hold the same records.
   */
  root(): Promise<string | undefined>;
  /**
   * Runs `run` with the file held for all of its reads and writes, so that no one else's calls
   * come between them. Everything `run` writes is one commit. If `run` throws, nothing is written,
   * and the call rejects with what `run` threw. `run` must not be async: the types refuse an async
   * function, and at run time it is refused with "invalid".
   *
   * @example
   * await db.transaction((tx) => {
   *   const todo = tx.get("todos", id);
   *   if (todo && !todo.done) tx.update("todos", id, { done: true });
   * });
   */
  transaction<R>(run: (tx: Tx<Schema>) => NotAsync<R>): Promise<R>;
  /** The database's whole file. Use it to save the database elsewhere, or to open a copy with `adapter: memory({ [name]: bytes })`. */
  toBytes(): Promise<Uint8Array<ArrayBuffer>>;
  /** How large the database's file is, in bytes. */
  sizeBytes(): Promise<number>;
  /**
   * Syncs with another copy, such as a server's.
   * `exchange` takes each request to that copy and resolves to that copy's `answerSync` reply.
   * `options.onChange` is called with the records that each reply changed here, so you can read
   * them again. They are already saved, even if the sync then fails.
   * Returns `same`, which says whether the two copies ended with the same records. They do unless
   * one copy was written to during the sync.
   * A sync that fails partway needs no repair. Sync again. An error that `exchange` or `onChange`
   * throws ends the sync and reaches you as it is.
   *
   * @example
   * await db.sync(httpExchange("/api/sync"), { onChange: (changed) => refresh(changed) });
   */
  sync(
    exchange: (request: SyncRequest) => Promise<SyncReply>,
    options?: SyncCallOptions,
  ): Promise<Synced>;
  /**
   * Answers a request from a copy that syncs with this one. It merges in the records the request
   * brings, then answers with what it asks for, within 512 KB. It keeps nothing about who asked.
   *
   * @throws {DbError} "version" if the request is of a newer protocol than this copy knows, and
   * "invalid" if it is not a request.
   */
  answerSync(request: SyncRequest): Promise<SyncReply>;
  /**
   * Reads everything in the file and checks it against its hashes.
   *
   * @throws {DbError} "damaged" where the file is damaged.
   */
  verify(): Promise<void>;
  /**
   * Gives up the file for good, and makes the last commit safe from a power failure. Calls made
   * after `close` reject with "closed".
   */
  close(): Promise<void>;
};

type Hold<Schema extends Collections<Schema>> =
  | { kind: "released" }
  /** `wanted` is set when someone else asks for the file during acquiring. They get it after the calls waiting here. */
  | { kind: "acquiring"; db: Promise<Db<Schema>>; wanted: boolean }
  | { kind: "held"; db: Db<Schema>; file: SyncFile }
  | { kind: "closed" };

/** What `open` takes. */
export type OpenOptions = {
  /**
   * The name of this copy of the data, which stamps its writes. It must be unique to this copy, and
   * the same on every open: make it once, such as with `crypto.randomUUID()`, and store it. Every
   * tab of one browser shares one copy, so they pass the same name. It must not be empty or hold
   * whitespace.
   */
  device: string;
  /**
   * Where the file is kept. When left out, it is the browser's OPFS. Pass `memory()` for tests, demos
   * and copies that need not last.
   */
  adapter?: FileAdapter;
};

/**
 * Opens the database in the file `name`, shared with everyone who opens it through the same `adapter`.
 * By default that is every tab, in the browser's OPFS, and `open` must be called in a dedicated
 * worker.
 *
 * @throws {DbError} "damaged" if the file is not a database, and "invalid" if `device` is not a
 * device name.
 * @example
 * type Todo = { title: string; done: boolean };
 * const db = await open<{ todos: Todo }>("app.starling", { device });
 * await db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
 */
export async function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  { device, adapter = opfs() }: OpenOptions,
): Promise<SharedDb<Schema>> {
  await load();
  let hold: Hold<Schema> = { kind: "released" };

  // Always runs as a task of its own, or in `close`, so never between a call's start and its end:
  // `call` has no await between getting the database and using it.
  function handOver() {
    if (hold.kind !== "held") return;
    const { db, file } = hold;
    hold = { kind: "released" };
    try {
      db.close();
    } catch (error) {
      // Log rather than throw, because no call is waiting for this result.
      // No data is lost: every commit was written when it was made.
      console.error(`starlingdb: closing ${name} to hand it over failed`, error);
    } finally {
      file.close(); // `db.close` closes it too, unless it failed.
    }
  }

  /** An adapter may call this while a call here is running, so it does nothing until the next task. */
  function onWanted() {
    setTimeout(() => {
      if (hold.kind === "acquiring") hold.wanted = true;
      else handOver();
    });
  }

  /** Resolves once the file is open here. It stays open until `handOver`. */
  async function acquire(): Promise<Db<Schema>> {
    let file: SyncFile | undefined;
    try {
      file = await adapter.open(name, onWanted);
      const db = new Db<Schema>(file, device);
      // Hand over after the calls that were waiting for the file. They run before any new task.
      if (hold.kind === "acquiring" && hold.wanted) setTimeout(handOver);
      hold = { kind: "held", db, file };
      return db;
    } catch (error) {
      hold = { kind: "released" };
      file?.close();
      throw error;
    }
  }

  async function call<R>(run: (db: Db<Schema>) => R): Promise<R> {
    if (hold.kind === "closed") throw dbError("closed", `${name} is closed`);
    if (hold.kind === "released") hold = { kind: "acquiring", db: acquire(), wanted: false };
    const db = hold.kind === "held" ? hold.db : await hold.db;
    return run(db);
  }

  // Opens the file once now, so that a file that cannot be opened fails here and not on a later call.
  await call(() => {});

  return through(call, async () => {
    // Close after the calls already made, which are waiting for the file.
    while (hold.kind === "acquiring") await hold.db.catch(() => {});
    handOver();
    hold = { kind: "closed" };
  });
}

/**
 * Gives a code to a `WebAssembly.RuntimeError`, which is a bug in the engine, after which its state
 * cannot be trusted. Every error that the engine raises has a code already, and an error that the
 * app's own function threw, such as in a transaction, passes as it is.
 */
function coded(error: unknown): never {
  if (error instanceof WebAssembly.RuntimeError) {
    throw dbError(
      "unusable",
      `StarlingDB failed inside (${error.message}): open the database again`,
      error,
    );
  }
  throw error;
}

function through<Schema extends Collections<Schema>>(
  held: <R>(run: (db: Db<Schema>) => R) => Promise<R>,
  close: () => Promise<void>,
): SharedDb<Schema> {
  const call = <R>(run: (db: Engine<Schema>) => R) => held((db) => run(engine(db))).catch(coded);
  return {
    sync: (exchange, options) => syncStepwise(call, exchange, options),
    answerSync: (request) => call((db) => db.answerSync(request)),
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
    toBytes: () => call((db) => db.toBytes()),
    sizeBytes: () => call((db) => db.sizeBytes()),
    verify: () => call((db) => db.verify()),
    close,
  };
}
