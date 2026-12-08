// The calls that StarlingDB's own packages build on, and apps do not use. The engine has them, but
// the public types leave them out, so that each task has one way to do it: an app syncs two copies
// with `sync` and `answerSync`, and writes several records at once with `transaction`.
import type { SharedDb } from "./index";
import type {
  Change,
  Changed,
  Collections,
  Db,
  SyncReply,
  SyncRequest,
  Synced,
  Untyped,
} from "./starlingdb.js";

/** One sync on the asking copy, from `startSync` to the `syncStep` that returns what it did. */
export type Syncer = {
  /** The request to send now. */
  request(): SyncRequest;
  free(): void;
};

/** A record that `mergeFrom` changed, as it was before the merge and as it is after, each in its text encoding. */
export type Merged = Changed & { before?: string; after: string };

/** The calls that `Db` has besides its public ones. */
export type Internals<Schema extends Collections<Schema> = Untyped> = {
  /** Merges in every record of `other` that differs from this one's. */
  mergeFrom(other: Db<Schema>): Merged[];
  /** One record in its text encoding, or `undefined` if the database has never held it. */
  change(collection: string, id: string): Change | undefined;
  /** Every record in its text encoding, in key order. */
  changes(): Change[];
  /** Merges in records in their text encoding, in one commit. Returns the records it changed. */
  merge(changes: Change[]): Changed[];
  /** Starts a sync that the caller drives one step at a time. */
  startSync(): Syncer;
  /**
   * Merges in the answer to `syncer.request()`. `undefined` while there is more to do: send
   * `syncer.request()` again. What the sync did once it is over.
   */
  syncStep(syncer: Syncer, reply: SyncReply): Synced | undefined;
};

/** `Db` with its internal calls. */
export type Engine<Schema extends Collections<Schema> = Untyped> = Db<Schema> & Internals<Schema>;

/** Gives the internal calls of `db`, which it always has. */
export function engine<Schema extends Collections<Schema>>(db: Db<Schema>): Engine<Schema> {
  return db as Engine<Schema>;
}

/**
 * `SharedDb` with the calls that the sealed pair builds on. What `open` and `openInMemory` give has
 * them, but its type leaves them out.
 */
export type SharedEngine<Schema extends Collections<Schema> = Untyped> = SharedDb<Schema> & {
  /** One record in its text encoding. `undefined` if the database has never held the record. */
  change(collection: string, id: string): Promise<Change | undefined>;
  /** Every record in its text encoding, in key order. It reads the whole file. */
  changes(): Promise<Change[]>;
  /** Merges in records in their text encoding, in one commit. Resolves to the records it changed. */
  merge(changes: Change[]): Promise<Changed[]>;
};
