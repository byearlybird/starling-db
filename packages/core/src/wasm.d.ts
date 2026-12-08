// The TypeScript face of wasm.rs. wasm.rs puts this file into the built package's declarations, in
// place of the untyped ones wasm-bindgen would write. This file holds types only. Queries stay
// plain objects that Rust reads and checks (query.rs). These types make the compiler check them
// first, field by field.
//
//   type Todo = { title: string; done: boolean; due?: string };
//   const db = new Db<{ todos: Todo }>(handle, "laptop");
//   db.query("todos", { where: { done: false, due: { lt: "2026-12-01" } }, orderBy: { title: "asc" } });
//
// The types say what the app writes. Nothing checks that stored records match them. A record
// merged from a copy running other code can lack a field, or hold another type in it.

/** A value that a query can compare and sort by. It is anything except an array or an object. */
export type Scalar = null | boolean | number | string;

/** Any JSON value. A record's field can hold any of these. */
export type Json = Scalar | Json[] | { [key: string]: Json };

/** A database whose collections are not described. It can hold any collection, with any fields. */
export type Untyped = Record<string, Record<string, Json>>;

/**
 * The fields of record type `T` that can hold a scalar. A query can filter, sort and count by these
 * fields.
 */
export type ScalarField<T> = {
  [F in keyof T & string]-?: [Extract<T[F], Scalar>] extends [never] ? never : F;
}[keyof T & string];

/** The bounds that a query can set on a field of type `V`. Only strings and numbers have bounds. */
export type Range<V> = [V] extends [never] ? unknown : { lt?: V; lte?: V; gt?: V; gte?: V };

/**
 * How a query can match a string field by its start, its end or text that it includes. Matching is
 * case-sensitive.
 */
export type TextTests<V> = [V] extends [never]
  ? unknown
  : { startsWith?: string; endsWith?: string; includes?: string };

/**
 * The tests that a query can put one field of type `V` to. A condition must name at least one test.
 * `not` leaves out records that lack the field. An empty `in` matches nothing.
 */
export type Tests<V> = { not?: V; in?: V[] } & Range<Extract<V, string | number>> &
  TextTests<Extract<V, string>>;

/** The one test of a field that holds an array `A`. It checks that a scalar is in the array. */
export type Contains<A extends readonly unknown[]> = [A] extends [never]
  ? never
  : { contains: Extract<A[number], Scalar> };

/**
 * What one field of type `V` must be. It must equal a value, or pass every test that the condition
 * names. A field that holds an array must hold the value.
 */
export type Condition<V> =
  | Extract<V, Scalar>
  | ([Extract<V, Scalar>] extends [never] ? never : Tests<Extract<V, Scalar>>)
  | Contains<Extract<V, readonly unknown[]>>;

/** The fields of record type `T` that can hold an array. A query can ask what they contain. */
export type ArrayField<T> = {
  [F in keyof T & string]-?: [Extract<T[F], readonly unknown[]>] extends [never] ? never : F;
}[keyof T & string];

/**
 * What `any` or `all` holds. It is a list of `where`s. One of them (`any`) or every one (`all`)
 * must hold. A record that has a field named `any` or `all` can still test that field, because no
 * field's condition is an array.
 */
type Joined<T, F> = F extends "any" | "all" ? Where<T>[] : string extends F ? Where<T>[] : never;

/** Conditions on a record's fields. All of them must hold. `any` and `all` nest `where`s. */
export type Where<T> = {
  [F in ScalarField<T> | ArrayField<T> | "any" | "all"]?:
    | (F extends keyof T ? Condition<T[F]> : never)
    | Joined<T, F>;
};

/** One field to sort by, mapped to its direction, such as `{ due: "desc" }`. It names one field only. */
export type Order<T> = {
  [F in ScalarField<T>]: { [K in F]: "asc" | "desc" } & {
    [O in Exclude<ScalarField<T>, F>]?: never;
  };
}[ScalarField<T>];

/**
 * What to read from a collection: which records, in what order, and how many.
 *
 * @example
 * db.query("todos", { where: { done: false }, orderBy: { due: "asc" }, limit: 20 });
 */
export type Query<T> = {
  /** When left out, every live record of the collection matches. */
  where?: Where<T>;
  /**
   * Sorts by the field, then by record ID. It leaves out records that lack a scalar in the field.
   * An array sorts by each field in turn, and the first field decides most. It leaves out records
   * that lack a scalar in any of those fields. The IDs follow the last field's direction. When left
   * out, records come in record-ID order.
   */
  orderBy?: Order<T> | Order<T>[];
  /** How many matches to skip before the first one returned. It is a whole number, zero or more. */
  offset?: number;
  /** It must be a positive integer. */
  limit?: number;
};

/** One record that a query found. */
export type Found<T> = { id: string; values: T };

/** When a field was written. In a merge, the later counter wins. The device settles ties. */
export type Stamp = { counter: number; device: string };

/** What a database holds under an ID: a live record, a deleted one, or nothing ever. */
export type State<T> = { kind: "live"; values: T } | { kind: "deleted" } | { kind: "absent" };

/** One write in a `Db.write` call. */
export type Write<Schema> = {
  [C in keyof Schema & string]:
    | { op: "insert"; collection: C; id: string; values: Schema[C] }
    | { op: "update"; collection: C; id: string; values: Partial<Schema[C]> }
    | { op: "delete"; collection: C; id: string };
}[keyof Schema & string];

/** A record in its text encoding, in the form that another database's `merge` takes. */
export type Change = { collection: string; id: string; record: string };

/**
 * One field of a record's text encoding. `stamp` holds the field's stamp as `<counter>.<device>`.
 * `json` holds its value as JSON text.
 */
export type RecordField = { name: string; stamp: string; json: string };

/**
 * Returns the fields of a record in its text encoding, as a `Change` holds it. Returns `undefined`
 * for a deleted record.
 */
export function recordFields(record: string): RecordField[] | undefined;

/**
 * How a record differs between two versions. `before` and `after` say what each version is.
 * `fields` holds each field whose value differs, and leaves out the side that lacks the field. A
 * deleted or absent version has no fields.
 */
export type RecordChange = {
  before: "live" | "deleted" | "absent";
  after: "live" | "deleted" | "absent";
  fields: { [name: string]: { before?: Json; after?: Json } };
};

/**
 * Compares two versions of a record, each in its text encoding, as `diff` and `mergeFrom` give
 * them. Leave one out if there is no such version. It compares values and not stamps.
 */
export function recordDiff(before?: string, after?: string): RecordChange;

/** Returns the text encoding of a live record with these fields. */
export function recordText(fields: RecordField[]): string;

/**
 * What a copy sends to the copy that it syncs with. `SyncSession.request()` gives each request.
 * `Db.answerSync` answers it. Every part is optional. Each request and answer takes at most 512 KB.
 * The exception is a record larger than that, which travels alone. A request is plain JSON.
 */
export type SyncRequest = {
  /**
   * The version of the sync protocol that the asking copy speaks. It is 1 today. A copy refuses a
   * request of a later version than it knows, with the error code "version".
   */
  v: number;
  /**
   * The asking copy's root. Only the first request holds it. If the answering copy's root differs,
   * its answer starts with the summary of its root.
   */
  root?: string;
  /**
   * The nodes of the answering copy's tree whose summaries the asking copy wants. Each node is 32
   * hex characters, and all of them come in one string.
   */
  nodes?: string;
  /** The records that the asking copy wants, by their keys in the tree. */
  keys?: string[];
  /**
   * Records that both copies hold and that differ. Each is a key with the outline of the asking
   * copy's record. The outline is the record's text without the values. The answer brings the
   * fields that the other copy's record wins. In `want`, it names the fields that the other record
   * does not win.
   */
  have?: [key: string, outline: string][];
  /** Records that the asking copy sends. The answering copy merges them in first. */
  changes?: Change[];
  /**
   * Asks for every record after this key, in key order, as many as fit. "" asks from the first
   * record.
   */
  after?: string;
};

/**
 * What `Db.answerSync` answers a request with. The answer leaves out each part except `root` when
 * that part is empty. A reply is plain JSON.
 */
export type SyncReply = {
  /** The answering copy's root when it answers. It is `null` when the copy holds no records. */
  root: string | null;
  /**
   * Summaries of the nodes that the request asked for, as many as fit. A summary holds a node's
   * keys and the hashes of its values and children.
   */
  nodes?: string[];
  /**
   * The records that the request asked for, as many as fit. For records in `have`, it holds only
   * the fields that win.
   */
  changes?: Change[];
  /**
   * The keys in `have` whose record on the asking copy wins some fields. Each key comes with the
   * names of those fields. The asking copy sends those fields next.
   */
  want?: [key: string, fields: string[]][];
  /**
   * The key of the last record sent. The next request asks for the records after it. It is set when
   * not every record after `after` fit.
   */
  after?: string;
  /**
   * Says that the answering copy no longer holds something that the request asked for, because the
   * copy was written to in the meantime.
   */
  gone?: boolean;
};

/**
 * One sync on the asking copy. It lasts from `Db.askSync` to the `finishSync` call that returns
 * "same" or "differ". It holds what this copy has learned of the other copy's tree. It holds
 * nothing of this copy's own file, so the app may write to the database between steps.
 */
export class SyncSession {
  private constructor();
  /** Returns the request to send now. */
  request(): SyncRequest;
  free(): void;
}

/**
 * A record that a merge changed in this database, so the app should read it again. Its collection
 * may be one that the schema lacks.
 */
export type Changed = { collection: string; id: string };

/**
 * A record that two databases hold differently. `before` is the first database's record and `after`
 * is the other's, each in its text encoding, as a `Change` holds it. Either is left out if that
 * database has never held the record. `recordDiff` compares them.
 */
export type RecordDiff = { collection: string; id: string; before?: string; after?: string };

/**
 * A record that `mergeFrom` changed, as it was before the merge and as it is after, each in its
 * text encoding. `before` is left out if the database did not hold the record. `recordDiff`
 * compares them.
 */
export type Merged = Changed & { before?: string; after: string };

/** Which copy a value comes from in a merge. `ours` is the database merged into. */
export type Side = "ours" | "theirs";

/**
 * An edit that a merge drops. Either both sides set `field` to different values, and the merge
 * keeps the `kept` side's value (`base` is the value where the two last agreed, left out if there
 * was none), or one side deleted the record and the other edited the fields in `dropped`.
 */
export type Conflict =
  | {
      collection: string;
      id: string;
      field: string;
      base?: Json;
      ours: Json;
      theirs: Json;
      kept: Side;
    }
  | {
      collection: string;
      id: string;
      deletedBy: Side;
      dropped: { [field: string]: Json };
      kept: Side;
    };

/**
 * What `Db` needs from the file that it lives in. These are the six methods that it calls on an
 * OPFS file's `FileSystemSyncAccessHandle`. That handle is a `SyncFile`. Anything else with these
 * methods also works, such as `memoryFile` from `@starlingdb/core`. `read` and `write` return how many
 * bytes they moved. `read` returns fewer bytes than the buffer holds only at the end of the file.
 */
export type SyncFile = {
  read(buffer: Uint8Array, options: { at: number }): number;
  write(bytes: Uint8Array, options: { at: number }): number;
  truncate(lengthBytes: number): void;
  flush(): void;
  getSize(): number;
  close(): void;
};

/**
 * What kind of failure an error is. Every error that StarlingDB throws has one, as its `code`. A
 * code never changes its meaning, but more codes may be added.
 * - "invalid": the call asked for something the database cannot do, such as a query it cannot read,
 *   or a value that JSON cannot hold
 * - "exists": `insert` was given an ID that a live record already has
 * - "not-found": `update` or `delete` was given an ID that no record has ever had
 * - "deleted": `insert` or `update` was given the ID of a deleted record, which stays retired
 * - "version": the other copy speaks a newer sync protocol, so update this one
 * - "damaged": the file, or a record from another copy, does not hold what it should
 * - "busy": the file is open elsewhere
 * - "unusable": a write failed earlier, so open the database again
 * - "io": the file could not be read or written
 * - "closed": the database was closed, so open it again
 * - "secret": the records are sealed with another `secret` than the one this database was opened with
 * - "network": a sync request did not reach the server, or its answer did not come back
 * - "http": the server answered a sync request with a status that is not a success
 * - "gone": the server answered 410: it no longer has the database
 */
export type ErrorCode =
  | "invalid"
  | "exists"
  | "not-found"
  | "deleted"
  | "version"
  | "damaged"
  | "busy"
  | "unusable"
  | "io"
  | "closed"
  | "secret"
  | "network"
  | "http"
  | "gone";

/**
 * An error that a database throws. To tell errors apart, check its `code` and not its message.
 *
 * @example
 * try {
 *   db.insert("todos", id, todo);
 * } catch (error) {
 *   if ((error as DbError).code !== "exists") throw error;
 * }
 */
export type DbError = Error & { code: ErrorCode };

/**
 * What a field of type `V` may hold: JSON. A `Date`, `Map`, `Set`, function or `bigint` is
 * refused, at any depth, because JSON would store it as something else and the record would read
 * back as another type. A field typed `unknown` or `any` is let through, and checked when written.
 */
export type JsonLike<V> = unknown extends V
  ? V
  : V extends Json | undefined
    ? V
    : V extends ((...args: never[]) => unknown) | bigint | symbol
      ? never
      : { [K in keyof V]: JsonLike<V[K]> };

/**
 * What a schema must be. It maps each collection's name to the type of its records, whose fields
 * hold JSON. A record type that holds a `Date` fails here: store `date.toISOString()` instead.
 */
export type Collections<Schema> = { [C in keyof Schema]: JsonLike<Schema[C]> };

/**
 * What a `transaction` function may return: anything but a promise. A transaction ends when its
 * function returns, so the function must not be async.
 */
export type NotAsync<R> = R extends PromiseLike<unknown> ? never : R;

/** What both `Db` and a transaction's `tx` can do. On `Db`, each write is a commit of its own. */
interface Operations<Schema> {
  /**
   * Creates a record.
   *
   * @throws {DbError} "exists" if a live record has the ID, and "deleted" if a deleted one has it.
   * @example
   * db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
   */
  insert<C extends keyof Schema & string>(collection: C, id: string, values: Schema[C]): void;
  /**
   * Sets some fields of a live record. It leaves the other fields alone.
   *
   * @throws {DbError} "not-found" if no record has ever had the ID, and "deleted" if the record is
   * deleted.
   * @example
   * db.update("todos", id, { done: true });
   */
  update<C extends keyof Schema & string>(
    collection: C,
    id: string,
    values: Partial<Schema[C]>,
  ): void;
  /**
   * Deletes a record and retires its ID, so that no record can use the ID again. Deleting a record
   * that is already deleted does nothing.
   *
   * @throws {DbError} "not-found" if no record has ever had the ID.
   */
  delete(collection: keyof Schema & string, id: string): void;
  /** Returns the record's values, or `undefined` if the record is missing or deleted. */
  get<C extends keyof Schema & string>(collection: C, id: string): Schema[C] | undefined;
  /** Says whether a record is live, deleted, or was never here. Only this tells the last two apart. */
  state<C extends keyof Schema & string>(collection: C, id: string): State<Schema[C]>;
  /**
   * Returns the matching live records. Without `options`, it returns every record in ID order.
   *
   * @throws {DbError} "invalid" if `options` is not a query.
   * @example
   * const open = db.query("todos", { where: { done: false }, orderBy: { title: "asc" } });
   */
  query<C extends keyof Schema & string>(
    collection: C,
    options?: Query<Schema[C]>,
  ): Found<Schema[C]>[];
  /**
   * Returns how many records `query` would give for the same `options`, without their offset and
   * limit. This is the total that a paged table shows.
   */
  count<C extends keyof Schema & string>(collection: C, options?: Query<Schema[C]>): number;
  /**
   * Counts how many matching records hold each value of `field`. The key `undefined` counts records
   * that lack a scalar in that field.
   */
  countBy<C extends keyof Schema & string, F extends ScalarField<Schema[C]>>(
    collection: C,
    field: F,
    options?: { where?: Where<Schema[C]> },
  ): Map<Extract<Schema[C][F], Scalar> | undefined, number>;
  /**
   * Returns the names of the collections that anything was ever written to, in order. The list is
   * what the file holds, which may be more than `Schema` names. A collection whose records are all
   * deleted is still listed.
   */
  collections(): string[];
  /**
   * Returns the stamp that each field of a live record was last written at. Returns `undefined` if
   * the record is missing or deleted. For each field, a merge keeps the write with the later stamp.
   */
  stamps<C extends keyof Schema & string>(
    collection: C,
    id: string,
  ): Record<string, Stamp> | undefined;
  /**
   * Returns the IDs of the collection's deleted records, in order, up to `limit` of them. `query`
   * leaves these records out, because a deleted record holds nothing to filter or sort by.
   */
  deletedIds<C extends keyof Schema & string>(collection: C, limit?: number): string[];
  /** Returns how many of the collection's records are deleted. */
  deletedCount(collection: keyof Schema & string): number;
}

/**
 * One open database, in one file. Every call is synchronous. This is the class that a server or a
 * worker uses directly. In a browser tab, `open` from `@starlingdb/core` gives a `SharedDb`, which
 * has the same calls and shares the file between tabs.
 *
 * @example
 * type Todo = { title: string; done: boolean };
 * const db = new Db<{ todos: Todo }>(memoryFile(), "laptop");
 * db.insert("todos", "t1", { title: "Buy milk", done: false });
 * db.query("todos", { where: { done: false } });
 */
export class Db<Schema extends Collections<Schema> = Untyped> {
  /**
   * Opens the database in a file, and takes ownership of the file's handle. The handle is an OPFS
   * file's `FileSystemSyncAccessHandle`, or any other `SyncFile`. An empty file becomes an empty
   * database. `device` names this copy in its writes. It must be unique to this copy. Keep it the
   * same on every open where you can. A change is still safe.
   *
   * @throws {DbError} "damaged" if the file is not a database, and "invalid" if `device` is empty or
   * holds whitespace.
   */
  constructor(handle: SyncFile, device: string);
  /**
   * Returns the root hash, as 32 hex characters. Two databases have equal roots exactly when they
   * hold the same records. Returns `undefined` when the database is empty.
   */
  root(): string | undefined;
  /**
   * Calls `run` with a `tx` to read and write through. Then it commits everything `run` wrote as
   * one commit, and returns what `run` returned. If `run` throws, nothing is written. `run` must
   * not be async.
   *
   * @example
   * db.transaction((tx) => {
   *   const todo = tx.get("todos", id);
   *   if (todo && !todo.done) tx.update("todos", id, { done: true });
   * });
   */
  transaction<R>(run: (tx: Tx<Schema>) => NotAsync<R>): R;
  /**
   * Makes many writes in one commit. Either all of them happen or none do. Use it to load in bulk.
   *
   * @throws {DbError} What `insert`, `update` and `delete` throw. Then none of the writes happen.
   */
  write(writes: Write<Schema>[]): void;
  /**
   * Merges in every record of another open database that differs from this one's. Returns the
   * records it changed here, each as it was before the merge and as it is after.
   */
  mergeFrom(other: Db<Schema>): Merged[];
  /**
   * Lists every record that this database and `other` hold differently, in key order. It reads only
   * the parts of the two files that differ, and changes neither.
   */
  diff(other: Db<Schema>): RecordDiff[];
  /**
   * Lists the edits that merging `other` into this database would drop, in key order. `base` is
   * where the two copies last agreed, such as the copy that a branch was made from. An edit is a
   * field that one side wrote since `base`. A field that both sides set to the same value is not a
   * conflict. It changes none of the three databases, which must be different databases.
   */
  conflicts(other: Db<Schema>, base: Db<Schema>): Conflict[];
  /**
   * Returns the database's whole file. You can save it elsewhere, or open it with
   * `new Db(memoryFile(bytes), device)`.
   */
  toBytes(): Uint8Array<ArrayBuffer>;
  /** Returns how large the database's file is. */
  sizeBytes(): number;
  /**
   * Reads everything in the file and checks it against its hashes. Throws where the file is
   * damaged. Other calls check only what they read, the first time they read it. So damage
   * elsewhere goes unfound until something reads it.
   */
  verify(): void;
  /**
   * Returns one record in its text encoding, in the form that `merge` takes. Returns `undefined` if
   * this database has never held the record.
   */
  change(collection: string, id: string): Change | undefined;
  /** Returns every record in the form that `merge` takes, in key order. It reads the whole file. */
  changes(): Change[];
  /**
   * Merges changes from another database in one commit. The changes may come in any order, and any
   * number of times. Returns the records it changed here.
   */
  merge(changes: Change[]): Changed[];
  /**
   * Answers a request from a copy that syncs with this one. It merges in the records that the
   * request brings. Then it answers with the nodes and records that the request asks for, as much
   * as fits in 512 KB. It keeps nothing about who asked. So any copy may ask at any time, and a
   * lost request or answer needs no repair.
   *
   * @throws {DbError} "version" if the request is of a newer protocol than this copy knows, and
   * "invalid" if it is not a request.
   */
  answerSync(request: SyncRequest): SyncReply;
  /**
   * Starts a sync with another copy. Send `session.request()` to that copy, and finish with its
   * answer. Each request and answer takes at most 512 KB of JSON.
   */
  askSync(): SyncSession;
  /**
   * Merges in `reply`, which is the answer to `session.request()`. Returns the records it changed
   * here in `changed`, and what is left to do in `next`:
   * - A request: send it, and finish with its answer the same way.
   * - "same": both copies hold the same records.
   * - "differ": one copy was written to while they synced, so ask again.
   */
  finishSync(
    session: SyncSession,
    reply: SyncReply,
  ): { changed: Changed[]; next: SyncRequest | "same" | "differ" };
  /**
   * Flushes and releases the file, so that it can be opened again. Afterwards, the object cannot be
   * used.
   */
  close(): void;
}
export interface Db<Schema extends Collections<Schema> = Untyped> extends Operations<Schema> {}

/**
 * What a `transaction` function is given. It works only until that function returns. Its reads see
 * its own writes.
 */
export class Tx<Schema extends Collections<Schema> = Untyped> {
  private constructor();
}
export interface Tx<Schema extends Collections<Schema> = Untyped> extends Operations<Schema> {}
