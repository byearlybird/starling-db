import type { FileAdapter } from "./adapter";
import { memoryFile } from "./memory-file";
import type { SyncFile } from "./starling-db.js";

/**
 * Keeps files in memory. A file keeps its bytes when it is closed, so it can be opened again with
 * the same adapter. Everything is gone once the adapter is. It works anywhere, not only in a worker.
 *
 * `initial` holds files to start with, by name: the bytes of a database's file, or of `toBytes`.
 * They are copied.
 *
 * @example
 * const shared = await open("test", { adapter: memory() });
 * const bytes = await shared.use((db) => db.toBytes());
 * const copy = await open("copy", { adapter: memory({ copy: bytes }) });
 */
export function memory(initial: Record<string, Uint8Array> = {}): FileAdapter {
  const files = new Map<string, SyncFile>(
    Object.entries(initial).map(([name, bytes]) => [name, memoryFile(bytes)]),
  );
  /** Who has each open file. `closed` resolves once they close it. */
  const holders = new Map<string, { onWanted: () => void; closed: Promise<void> }>();

  return {
    async open(name, onWanted) {
      for (;;) {
        const holder = holders.get(name);
        if (!holder) break;
        holder.onWanted();
        await holder.closed;
      }
      let release = () => {};
      const holder = { onWanted, closed: new Promise<void>((resolve) => (release = resolve)) };
      holders.set(name, holder);
      const file = files.get(name) ?? memoryFile();
      files.set(name, file);
      return {
        ...file,
        close() {
          if (holders.get(name) === holder) holders.delete(name);
          release();
        },
      };
    },

    async remove(name) {
      if (!holders.has(name)) files.delete(name);
    },

    list: async () => [...files.keys()],
  };
}
