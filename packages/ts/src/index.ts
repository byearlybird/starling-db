// One database for everyone who opens its file, such as every tab of an origin.
// A database keeps the file open until someone else asks its adapter for it. It then closes the
// file between two of its own calls, and takes it back the next time it is called.
import { Db } from "./starling-db.js";
import type { Collections, NotAsync, SyncFile, Untyped } from "./starling-db.js";
import type { FileAdapter } from "./adapter";
import { dbError } from "./error";
import { load } from "./load";
import { opfs } from "./opfs";

export type { FileAdapter } from "./adapter";
export { memory } from "./memory";
export { memoryFile } from "./memory-file";
export { opfs } from "./opfs";
export { sync } from "./sync";
export type { Exchange, SyncCallOptions, Synced } from "./sync";
export type {
  Change,
  Changed,
  Collections,
  DbError,
  ErrorCode,
  Found,
  Json,
  JsonLike,
  NotAsync,
  Order,
  Query,
  Scalar,
  ScalarField,
  Stamp,
  SyncFile,
  Syncer,
  SyncRangeReply,
  SyncReply,
  SyncRequest,
  Tx,
  Untyped,
  Where,
} from "./starling-db.js";

/** The `Db` that `use` lends. It has every call of `Db` but `close`, which `SharedDb` has. */
export type HeldDb<Schema extends Collections<Schema> = Untyped> = Omit<Db<Schema>, "close">;

/**
 * A database that `open` gives. Its file may be shared with others, such as the app's other tabs,
 * and only one of them has it at a time. `use` waits for the file, then lends the `Db` that reads
 * and writes it.
 *
 * @example
 * type Todo = { title: string; done: boolean };
 * const shared = await open<{ todos: Todo }>("app.starling");
 * const notDone = await shared.use((db) => {
 *   db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
 *   return db.query("todos", { where: { done: false } });
 * });
 */
export type SharedDb<Schema extends Collections<Schema> = Untyped> = {
  /**
   * Waits for the file, calls `run` with the database, and resolves to what `run` returned. No one
   * else's calls come between those that `run` makes. Each write is a commit of its own, so if `run`
   * throws, what it wrote before stays. To write all or nothing, use `db.transaction`.
   *
   * `db` works only until `run` returns, so `run` must not be async: the types refuse an async
   * function, and at run time the call rejects with "invalid".
   *
   * @throws {DbError} "closed" after `close`. Whatever `run` throws reaches you as it is.
   * @example
   * const todo = await shared.use((db) => db.get("todos", id)); // Todo | undefined
   */
  use<R>(run: (db: HeldDb<Schema>) => NotAsync<R>): Promise<R>;
  /**
   * Gives up the file for good. Calls made after `close` reject with "closed".
   */
  close(): Promise<void>;
};

type Hold<Schema extends Collections<Schema>> =
  | { kind: "released" }
  /** `wanted` is set when someone else asks for the file during acquiring. They get it after the calls waiting here. */
  | { kind: "acquiring"; db: Promise<Db<Schema>>; wanted: boolean }
  | { kind: "held"; db: Db<Schema>; file: SyncFile };

/** What `open` takes. */
export type OpenOptions = {
  /**
   * A name for this copy of the data, which stamps its writes. When left out, it is a random name
   * that changes from time to time. Pass one to tell from `stamps` which copy wrote a field. No other
   * copy may use the same name, and it must not be empty or hold whitespace.
   */
  device?: string;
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
 * @throws {DbError} "damaged" if the file is not a database, and "invalid" if `device` is empty or
 * holds whitespace.
 * @example
 * type Todo = { title: string; done: boolean };
 * const shared = await open<{ todos: Todo }>("app.starling");
 * await shared.use((db) => {
 *   db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
 * });
 */
export async function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  { device, adapter = opfs() }: OpenOptions = {},
): Promise<SharedDb<Schema>> {
  await load();
  let hold: Hold<Schema> = { kind: "released" };
  // Apart from `hold`, because calls made before `close` may still be waiting for the file.
  let isClosed = false;

  // Always runs as a task of its own, or in `close`, so never between a call's start and its end:
  // `use` has no await between getting the database and using it.
  function handOver() {
    if (hold.kind !== "held") return;
    const { db, file } = hold;
    hold = { kind: "released" };
    try {
      db.close();
    } catch (error) {
      // Log rather than throw, because no call is waiting for this result.
      // No data is lost: every commit was written when it was made.
      console.error(`starling-db: closing ${name} to hand it over failed`, error);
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
      // In an async function, so that an adapter that throws at once fails after `use` has set `hold`.
      file = await (async () => adapter.open(name, onWanted))();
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

  async function use<R>(run: (db: HeldDb<Schema>) => NotAsync<R>): Promise<R> {
    if (isClosed) throw dbError("closed", `${name} is closed`);
    if (hold.kind === "released") hold = { kind: "acquiring", db: acquire(), wanted: false };
    try {
      return notAsync(run(hold.kind === "held" ? hold.db : await hold.db) as R);
    } catch (error) {
      return coded(error);
    }
  }

  // Opens the file once now, so that a file that cannot be opened fails here and not on a later call.
  await use(() => {});

  return {
    use,
    async close() {
      isClosed = true;
      // Close after the calls already made, which are waiting for the file.
      if (hold.kind === "acquiring") await hold.db.catch(() => {});
      handOver();
    },
  };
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

/** Refuses a promise from a `use` function. By the time it settles, another tab may have the file. */
function notAsync<R>(returned: R): R {
  if (typeof (returned as { then?: unknown } | null | undefined)?.then !== "function")
    return returned;
  // The function goes on running after this throws. If it then fails, the error below is the one
  // the caller sees.
  Promise.resolve(returned).catch(() => {});
  throw dbError("invalid", "a function given to `use` must not be async");
}
