// The TypeScript face of wasm.rs, which puts this file into the built package's declarations in
// place of the untyped ones wasm-bindgen would write. Types only: queries stay plain objects that
// Rust reads and checks (query.rs), and these make the compiler check them first, per field.
//
//   type Todo = { title: string; done: boolean; due?: string };
//   const db = new Db<{ todos: Todo }>(handle, "laptop");
//   db.query("todos", { where: { done: false, due: { lt: "2026-12-01" } }, orderBy: { field: "title" } });
//
// The types say what the app writes; nothing checks that stored records match them. A record
// merged from a copy running other code can lack a field or hold another type in it.

/** A value a query can compare and sort by: anything but an array or an object. */
export type Scalar = null | boolean | number | string;

export type Json = Scalar | Json[] | { [key: string]: Json };

/** A database whose collections are not described: any collection, any fields. */
export type Untyped = Record<string, Record<string, Json>>;

/** The fields of record type `T` that can hold a scalar, so can be filtered, sorted and counted by. */
export type ScalarField<T> = {
  [F in keyof T & string]-?: [Extract<T[F], Scalar>] extends [never] ? never : F;
}[keyof T & string];

/** The bounds a field of type `V` can be held within; only strings and numbers have any. */
export type Range<V> = [V] extends [never] ? unknown : { lt?: V; lte?: V; gt?: V; gte?: V };

/** How a string field can be matched by its start. Matching is case-sensitive. */
export type TextTests<V> = [V] extends [never]
  ? unknown
  : { startsWith?: string; endsWith?: string; includes?: string };

/**
 * The tests one field of type `V` can be put to, of which at least one must be named. `not` leaves
 * out records without the field, and an empty `in` matches nothing.
 */
export type Tests<V> = { not?: V; in?: V[] } & Range<Extract<V, string | number>> &
  TextTests<Extract<V, string>>;

/** The one test of a field holding an array `A`: that a scalar is among its elements. */
export type Contains<A extends readonly unknown[]> = [A] extends [never]
  ? never
  : { contains: Extract<A[number], Scalar> };

/**
 * What one field of type `V` must be: equal to a value, or passing every test named; or, for an
 * array, holding a value.
 */
export type Condition<V> =
  | Extract<V, Scalar>
  | ([Extract<V, Scalar>] extends [never] ? never : Tests<Extract<V, Scalar>>)
  | Contains<Extract<V, readonly unknown[]>>;

/** The fields of record type `T` that can hold an array, so can be asked what they contain. */
export type ArrayField<T> = {
  [F in keyof T & string]-?: [Extract<T[F], readonly unknown[]>] extends [never] ? never : F;
}[keyof T & string];

/**
 * What `any` or `all` holds: `where`s of which one, or every one, must hold. A record with a field
 * of that name can still test it, since no field's condition is an array.
 */
type Joined<T, F> = F extends "any" | "all" ? Where<T>[] : string extends F ? Where<T>[] : never;

/** Conditions on a record's fields, all of which must hold, with `any` and `all` to nest `where`s. */
export type Conditions<T> = {
  [F in ScalarField<T> | ArrayField<T> | "any" | "all"]?:
    | (F extends keyof T ? Condition<T[F]> : never)
    | Joined<T, F>;
};

/** One set of conditions, or an array of sets of which any one must hold. */
export type Where<T> = Conditions<T> | Conditions<T>[];

/** One field to sort by, ascending unless `direction` says otherwise. */
export type Order<T> = { field: ScalarField<T>; direction?: "asc" | "desc" };

export type Query<T> = {
  /** Every live record of the collection when left out. */
  where?: Where<T>;
  /**
   * By the field, then by record ID, leaving out records without a scalar in the field. An array sorts by each
   * field in turn, the first deciding most, and leaves out records without a scalar in any of them. The IDs
   * follow the last field's direction. Record-ID order when left out.
   */
  orderBy?: Order<T> | Order<T>[];
  /** How many of the matches to pass over before the first one returned: a whole number, zero or more. */
  offset?: number;
  /** A positive integer. */
  limit?: number;
};

export type Found<T> = { id: string; values: T };

/** When a field was written: the later counter wins a merge, and the device settles ties. */
export type Stamp = { counter: number; device: string };

export type State<T> = { kind: "live"; values: T } | { kind: "deleted" } | { kind: "absent" };

/** One write of `Db.write`. */
export type Write<Schema> = {
  [C in keyof Schema & string]:
    | { op: "insert"; collection: C; id: string; values: Schema[C] }
    | { op: "update"; collection: C; id: string; values: Partial<Schema[C]> }
    | { op: "delete"; collection: C; id: string };
}[keyof Schema & string];

/** A record as another database's `merge` takes it, in its text encoding. */
export type Change = { collection: string; id: string; record: string };

/** One field of a record's text encoding: its stamp as `<counter>.<device>`, and its value as JSON text. */
export type RecordField = { name: string; stamp: string; json: string };

/** The fields of a record in its text encoding, as a `Change` holds it; `undefined` for a deleted record. */
export function recordFields(record: string): RecordField[] | undefined;

/** The text encoding of a live record with these fields. */
export function recordText(fields: RecordField[]): string;

/**
 * What a copy sends the one it syncs with: `SyncSession.request()` gives each, and `Db.answerSync`
 * answers it. Every part is optional, and each request and answer takes at most 512 KB, but for
 * a record larger than that, which travels alone. Plain JSON.
 */
export type SyncRequest = {
  /** The asking copy's root, in the first request. If the answering copy's differs, its answer starts with the summary of its root. */
  root?: string;
  /** Nodes of the answering copy's tree whose summaries are wanted: 32 hex characters each, in one string. */
  nodes?: string;
  /** Records wanted, by their keys in the tree. */
  keys?: string[];
  /**
   * Records both copies hold and that differ: each key with the outline of the asking copy's
   * record, which is its text without the values. The answer brings the fields the other copy's
   * record wins, and names in `want` the fields it does not.
   */
  have?: [key: string, outline: string][];
  /** Records sent, for the answering copy to merge in first. */
  changes?: Change[];
  /** Asks for every record after this key, in key order, as many as fit: "" from the first. */
  after?: string;
};

/** What `Db.answerSync` answers a request with. Each part but `root` is left out when empty. Plain JSON. */
export type SyncReply = {
  /** The answering copy's root as it answers: `null` when it holds no records. */
  root: string | null;
  /** Summaries of the nodes asked for, as many as fit: each node's keys and the hashes of its values and children. */
  nodes?: string[];
  /** The records asked for, as many as fit. Of those in `have`, only the fields that win. */
  changes?: Change[];
  /** The keys in `have` whose record on the asking copy wins some fields, with those fields' names: it sends them next. */
  want?: [key: string, fields: string[]][];
  /** When not every record after `after` fit: the key of the last one sent, to ask after next. */
  after?: string;
  /** The answering copy no longer holds something asked for: it was written to meanwhile. */
  gone?: boolean;
};

/**
 * One sync on the asking copy, from `Db.askSync` to the `finishSync` that returns "same" or
 * "differ". It holds what this copy has learned of the other's tree, and nothing of its own file,
 * so the database may be written to between steps.
 */
export class SyncSession {
  private constructor();
  /** The request to send now. */
  request(): SyncRequest;
  free(): void;
}

/** A record a merge changed in this database, to read again. Its collection may be one the schema lacks. */
export type Changed = { collection: string; id: string };

/**
 * What `Db` asks of the file it lives in: the six methods it calls on an OPFS file's
 * `FileSystemSyncAccessHandle`, which is one. Anything else with these methods serves, such as
 * `memoryFile` from `starlingdb`. `read` and `write` return how many bytes they moved,
 * `read` fewer than the buffer holds only at the end of the file.
 */
export type SyncFile = {
  read(buffer: Uint8Array, options: { at: number }): number;
  write(bytes: Uint8Array, options: { at: number }): number;
  truncate(lengthBytes: number): void;
  flush(): void;
  getSize(): number;
  close(): void;
};

/** What a schema must be: each collection's name mapped to the type of its records. */
export type Collections<Schema> = { [C in keyof Schema]: object };

/** What both `Db` and a transaction's `tx` can do. On `Db`, each write is a commit of its own. */
interface Operations<Schema> {
  /** Creates a record. An ID already in use, or deleted, throws. */
  insert<C extends keyof Schema & string>(collection: C, id: string, values: Schema[C]): void;
  /** Sets some fields of a live record, leaving the others alone. */
  update<C extends keyof Schema & string>(
    collection: C,
    id: string,
    values: Partial<Schema[C]>,
  ): void;
  /** Deletes a record and retires its ID. */
  delete(collection: keyof Schema & string, id: string): void;
  /** The record's values, or `undefined` if it is missing or deleted. */
  get<C extends keyof Schema & string>(collection: C, id: string): Schema[C] | undefined;
  state<C extends keyof Schema & string>(collection: C, id: string): State<Schema[C]>;
  /** The matching live records; without `options`, every record in ID order. */
  query<C extends keyof Schema & string>(
    collection: C,
    options?: Query<Schema[C]>,
  ): Found<Schema[C]>[];
  /** How many records `query` would give for the same `options` without their offset and limit: the total a paged table shows. */
  count<C extends keyof Schema & string>(collection: C, options?: Query<Schema[C]>): number;
  /** How many matching records hold each value of `field`, with `undefined` for records without a scalar there. */
  countBy<C extends keyof Schema & string, F extends ScalarField<Schema[C]>>(
    collection: C,
    field: F,
    where?: Where<Schema[C]>,
  ): Map<Extract<Schema[C][F], Scalar> | undefined, number>;
  /**
   * The names of the collections anything was ever written to, in order: what the file holds,
   * which may be more than `Schema` names. One whose records are all deleted is still among them.
   */
  collections(): string[];
  /**
   * The stamp each field of a live record was last written at, or `undefined` if the record is
   * missing or deleted. A merge keeps, for each field, the write with the later stamp.
   */
  stamps<C extends keyof Schema & string>(
    collection: C,
    id: string,
  ): Record<string, Stamp> | undefined;
  /**
   * The IDs of the collection's deleted records, in order, up to `limit` of them. `query` leaves
   * these out: a deleted record holds nothing to filter or sort by.
   */
  deletedIds<C extends keyof Schema & string>(collection: C, limit?: number): string[];
}

export class Db<Schema extends Collections<Schema> = Untyped> {
  /**
   * Opens the database in a file, taking over its handle: an OPFS file's
   * `FileSystemSyncAccessHandle`, or any other `SyncFile`. An empty file becomes an empty
   * database. `device` names this copy in its writes: unique to it. Keep it the same on every
   * open where you can, but a change is safe.
   */
  constructor(handle: SyncFile, device: string);
  /** 32 hex characters, equal for two databases exactly when they hold the same records; `undefined` when empty. */
  root(): string | undefined;
  /**
   * Calls `run` with a `tx` to read and write through, commits everything it wrote as one commit
   * and returns what `run` returned. If `run` throws, nothing is written. `run` must not be async.
   */
  transaction<R>(run: (tx: Tx<Schema>) => R): R;
  /** Many writes in one commit, all or none; for loading in bulk. */
  write(writes: Write<Schema>[]): void;
  /** Merges in every record of another open database that differs from this one's, and returns the records it changed here. */
  mergeFrom(other: Db<Schema>): Changed[];
  /** The database's whole file: to save elsewhere, or to open with `new Db(memoryFile(bytes), device)`. */
  toBytes(): Uint8Array<ArrayBuffer>;
  /** How large the database's file is. */
  sizeBytes(): number;
  /**
   * Reads everything in the file and checks it against its hashes, throwing where the file is
   * damaged. Other calls check only what they read, the first time they read it, so damage
   * elsewhere waits to be found.
   */
  verify(): void;
  /** One record as `merge` takes it, in its text encoding; `undefined` if this database has never held it. */
  change(collection: string, id: string): Change | undefined;
  /** Every record as `merge` takes it, in key order. It reads the whole file. */
  changes(): Change[];
  /** Merges changes from another database in one commit: any order, any number of times. Returns the records it changed here. */
  merge(changes: Change[]): Changed[];
  /**
   * Answers a request from a copy that syncs with this one: merges in the records it brings, then
   * answers with the nodes and records it asks for, as much as fits in 512 KB. Nothing is kept
   * about who asked, so any copy may ask at any time, and a request or an answer that is lost
   * needs no repair.
   */
  answerSync(request: SyncRequest): SyncReply;
  /**
   * Starts a sync with another copy: send `session.request()` there, and finish with its answer.
   * Each request and answer takes at most 512 KB of JSON.
   */
  askSync(): SyncSession;
  /**
   * Merges in `reply`, the answer to `session.request()`, and returns the records it changed here
   * and what is left to do. A request: send it, and finish with its answer the same way. "same":
   * both hold the same records. "differ": one of them was written to while they synced, so ask again.
   */
  finishSync(
    session: SyncSession,
    reply: SyncReply,
  ): { changed: Changed[]; next: SyncRequest | "same" | "differ" };
  /** Flushes and releases the file, so it can be opened again. The object cannot be used after. */
  close(): void;
}
export interface Db<Schema extends Collections<Schema> = Untyped> extends Operations<Schema> {}

/** What a `transaction` function is given. It works only until that function returns, and its reads see its writes. */
export class Tx<Schema extends Collections<Schema> = Untyped> {
  private constructor();
}
export interface Tx<Schema extends Collections<Schema> = Untyped> extends Operations<Schema> {}
