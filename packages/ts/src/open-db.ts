import { Db } from "./starling-db.js";
import type { Collections, SyncFile } from "./starling-db.js";

export type OpenOptions = {
  /**
   * A name for this copy of the data, which stamps its writes. When left out, it is a random name,
   * new on every open. Pass one to tell from `stamps` which copy wrote a field. No other copy may use
   * the same name, and it must not be empty or hold whitespace.
   */
  device?: string;
};

/** Opens the database in `file`, and closes `file` if that fails. The WebAssembly must be ready. */
export function openDb<Schema extends Collections<Schema>>(
  file: SyncFile,
  device: string | undefined,
): Db<Schema> {
  try {
    return new Db<Schema>(file, device);
  } catch (error) {
    file.close();
    throw error;
  }
}
