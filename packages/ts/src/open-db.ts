import { Db } from "./starling-db.js";
import type { Collections, SyncFile } from "./starling-db.js";

export type OpenOptions = {
  /**
   * A name for this copy of the data, to tell from `stamps` which copy wrote a field. Each open adds
   * random characters to it, as in `laptop-3f9a12bc04de`, so copies may share a name. It must not be
   * empty or hold whitespace.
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
