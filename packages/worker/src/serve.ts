// The worker's entry: `serve` in a dedicated worker, the only place a browser gives out the
// synchronous file handles starlingdb stores its files through.
//
//   // db.worker.ts
//   import { serve } from "starlingdb-worker/serve";
//   import { databases } from "./db";
//   serve(databases);
import { open } from "starlingdb";
import type { DatabaseClass } from "./database.js";
import { host } from "./host.js";
import type { Port } from "./protocol.js";

/** Answers the page's client for `databases`, the same classes, by the same names, as the page passes it. */
export function serve(databases: Record<string, DatabaseClass>) {
  host(self as unknown as Port, databases, {
    open: (file, device) => open(file, device),
    async remove(file) {
      const directory = await navigator.storage.getDirectory();
      await directory.removeEntry(file).catch(() => {}); // another tab may still have it open
    },
  });
}
