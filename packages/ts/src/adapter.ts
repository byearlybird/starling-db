import type { SyncFile } from "./starling-db.js";

/**
 * Where databases' files are kept. `opfs` keeps them in the browser, and `memory` in memory.
 *
 * A file is open in one place at a time, because two would write over each other's commits. So
 * `open` waits for whoever has the file to close it.
 */
export type FileAdapter = {
  /**
   * Opens the file `name`, and creates it empty if it is not there. Resolves once it is free.
   *
   * `onWanted` is called when someone else waits for the file. It may be called at any time and more
   * than once. A call that comes too late only makes a database give up its file once for nothing.
   *
   * The file's `close` lets the next one have it. Closing it again does nothing.
   */
  open(name: string, onWanted: () => void): Promise<SyncFile>;
  /** Deletes the file `name`. Does nothing if there is none, or if it is open. */
  remove(name: string): Promise<void>;
  /** The names of all the files here, in no order, whether they are open or not. */
  list(): Promise<string[]>;
};
