// Files in the origin private file system (OPFS), shared by every tab of an origin, with no tab in
// charge. The README's "In a browser" section says why the tabs pass a file between them.
// A Web Lock records which tab has the file, and frees it if that tab goes away.
// A BroadcastChannel carries "want" from a waiting tab to the tab that has the file.
import type { FileAdapter } from "./adapter";
import { dbError } from "./error";

/** How long to wait for the file handle of a tab that has gone away. Browsers free the handle within a few milliseconds. */
const HANDLE_WAIT_MS = 2000;

/**
 * Opens the file's one handle, for the tab that has the lock.
 * A tab that closes or crashes while it has the file loses its lock before the browser frees its
 * handle. So the handle can still be taken for a moment after the lock is granted. This function
 * waits for the handle to be freed.
 */
async function fileHandle(file: FileSystemFileHandle): Promise<FileSystemSyncAccessHandle> {
  const giveUpAtMs = performance.now() + HANDLE_WAIT_MS;
  for (;;) {
    try {
      return await file.createSyncAccessHandle();
    } catch (error) {
      const taken = error instanceof DOMException && error.name === "NoModificationAllowedError";
      if (!taken) throw dbError("io", `${file.name} could not be opened`, error);
      if (performance.now() > giveUpAtMs) {
        throw dbError("busy", `${file.name} is open elsewhere, outside this app's tabs`, error);
      }
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  }
}

async function root(): Promise<FileSystemDirectoryHandle> {
  const canOpen =
    typeof navigator !== "undefined" &&
    typeof navigator.storage?.getDirectory === "function" &&
    typeof FileSystemFileHandle !== "undefined" &&
    "createSyncAccessHandle" in FileSystemFileHandle.prototype;
  if (!canOpen) {
    throw dbError(
      "invalid",
      "opfs needs the origin private file system, which browsers give only to a dedicated worker. Open the database in one, or with `adapter: memory()`",
    );
  }
  try {
    return await navigator.storage.getDirectory();
  } catch (error) {
    throw dbError("io", "the browser refused this site's file storage", error);
  }
}

/** Keeps files in the browser's origin private file system. Works only in a dedicated worker. */
export function opfs(): FileAdapter {
  return {
    async open(name, onWanted) {
      const directory = await root();
      // Tabs may run different versions and must share this name, so its spelling must not change.
      const lockName = `starlingdb:${name}`;
      const channel = new BroadcastChannel(lockName);
      channel.onmessage = () => onWanted();

      let free = () => {};
      function release() {
        channel.close();
        free();
      }

      /** Tells of a tab that already waits. Its "want" may have come before this tab's channel opened. */
      async function hearWaiting() {
        const { pending } = await navigator.locks.query();
        if (pending?.some((lock) => lock.name === lockName)) onWanted();
      }

      try {
        const handle = await new Promise<FileSystemSyncAccessHandle>((opened, failed) => {
          // The lock is asked for before "want" is sent, so that a tab which misses the message
          // finds the request waiting. The lock is kept until `free`.
          navigator.locks
            .request(lockName, async () => {
              hearWaiting().catch(() => {}); // Only makes up for a missed message.
              let file: FileSystemFileHandle;
              try {
                file = await directory.getFileHandle(name, { create: true });
              } catch (error) {
                throw dbError("io", `${name} could not be made`, error);
              }
              const handle = await fileHandle(file);
              await new Promise<void>((resolve) => {
                free = resolve;
                opened(handle);
              });
            })
            .catch(failed);
          channel.postMessage("want");
        });
        return {
          read: (buffer, options) => handle.read(buffer, options),
          write: (bytes, options) => handle.write(bytes, options),
          flush: () => handle.flush(),
          getSize: () => handle.getSize(),
          close() {
            try {
              handle.close();
            } finally {
              release();
            }
          },
        };
      } catch (error) {
        release();
        throw error;
      }
    },

    async remove(name) {
      const directory = await root();
      await directory.removeEntry(name).catch(() => {}); // Ignore failure: another tab may still have it open.
    },

    async list() {
      const names: string[] = [];
      for await (const [name, { kind }] of (await root()).entries()) {
        if (kind === "file") names.push(name);
      }
      return names;
    },
  };
}
