import { open } from "@starlingdb/core";
import type { DatabaseDefinition } from "./database";
import { host } from "./host";
import type { Port } from "./protocol";

/**
 * Answers the page's client for `databases`.
 * Pass the same definitions, under the same names, as the page passes to `createClient`.
 */
export function serve(databases: Record<string, DatabaseDefinition>) {
  host(self as unknown as Port, databases, {
    open: (file, options) => open(file, options),
    async remove(file) {
      const directory = await navigator.storage.getDirectory();
      await directory.removeEntry(file).catch(() => {}); // Ignore failure: another tab may still have it open.
    },
  });
}
