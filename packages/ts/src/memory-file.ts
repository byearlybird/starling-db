import type { SyncFile } from "./starlingdb.js";

/** Makes a file in memory. It starts empty, or as a copy of `bytes`: the bytes of a database's file, or of its `toBytes`. */
export function memoryFile(bytes?: Uint8Array): SyncFile {
  // Once the file has grown, `held` is longer than the file, so that not every write copies it.
  // Past the file's end it holds zeros, which is what a file reads when it grows over them.
  // It starts as a copy of `bytes`. Use `new Uint8Array`, not `slice`, because `slice` would not
  // copy a Node `Buffer`.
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
      if (written.length === 0) return 0; // Writing nothing past the end does not lengthen a file.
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
