// A database's file held in memory, gone when nothing holds it any more: for tests, demos and
// copies that need not last. `Db` reads and writes it as it does an OPFS file, through the same
// six methods.
//
//   const db = new Db<Schema>(memoryFile(), "laptop");
//   const copy = new Db<Schema>(memoryFile(db.toBytes()), "phone");
import type { SyncFile } from "./starlingdb.js";

/** A file in memory that starts empty, or as a copy of `bytes`: those of a database's file, or its `toBytes`. */
export function memoryFile(bytes?: Uint8Array): SyncFile {
  // Longer than the file once it has grown, so that not every write copies it. Past the file's
  // end it holds zeros, which is what a file that grows over them reads.
  // A copy, which `slice` would not make of a Node `Buffer`.
  let held = bytes ? new Uint8Array(bytes) : new Uint8Array(0);
  let sizeBytes = held.length;

  function reserve(lengthBytes: number) {
    if (lengthBytes <= held.length) return;
    const larger = new Uint8Array(Math.max(lengthBytes, held.length * 2));
    larger.set(held.subarray(0, sizeBytes));
    held = larger;
  }

  return {
    read(buffer, { at }) {
      const count = Math.max(0, Math.min(buffer.length, sizeBytes - at));
      buffer.set(held.subarray(at, at + count));
      return count;
    },
    write(written, { at }) {
      if (written.length === 0) return 0; // writing nothing past the end does not lengthen a file
      const end = at + written.length;
      reserve(end);
      held.set(written, at);
      if (end > sizeBytes) sizeBytes = end;
      return written.length;
    },
    truncate(lengthBytes) {
      if (lengthBytes < sizeBytes) held.fill(0, lengthBytes, sizeBytes);
      else reserve(lengthBytes);
      sizeBytes = lengthBytes;
    },
    getSize: () => sizeBytes,
    flush() {},
    close() {},
  };
}
