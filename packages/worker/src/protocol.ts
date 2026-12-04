// The messages between the page (client.ts) and the worker (host.ts).

/** Whether a database is in step with its server. `gone`: the server said it no longer has it (410), so syncing stopped. */
export type SyncStatus = "syncing" | "synced" | "offline" | "gone";

/** How a database syncs: the library runs the loop. */
export type SyncOptions = {
  /** Where each request of a sync is POSTed, as JSON; the server answers with `answerSync`'s reply. */
  url: string;
  /** A WebSocket the server says "changed" on when another device synced something new. Optional. */
  live?: string;
  /** Sent with every request to `url`, such as `Authorization`. */
  headers?: Record<string, string>;
};

export type OpenOptions = {
  /** The database's file in this origin's OPFS, without an extension: `tasks` is `tasks.starling`. */
  file: string;
  /** Seals the database, as `sealed` does: 32 bytes. A second file, `<file>.sealed`, holds the sealed mirror. */
  secret?: Uint8Array;
  sync?: SyncOptions;
};

export type ToWorker =
  | ({ type: "open"; handle: number; database: string; device: string } & OpenOptions)
  | { type: "call"; id: number; handle: number; name: string; args: unknown[] }
  | { type: "sync"; id: number; handle: number }
  | { type: "close"; id: number; handle: number; destroy: boolean }
  | { type: "remove"; id: number; file: string };

export type ToPage =
  | { type: "result"; id: number; value: unknown }
  | { type: "error"; id: number; message: string }
  | { type: "changed"; handle: number }
  | { type: "status"; handle: number; status: SyncStatus };

/** One end of a channel: a `Worker` on the page, the worker's `self` in it, or a `MessagePort` in tests. */
export type Port = {
  postMessage(message: unknown): void;
  onmessage: ((event: MessageEvent) => unknown) | null;
  terminate?(): void;
};
