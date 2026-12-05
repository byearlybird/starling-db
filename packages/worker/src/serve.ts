import { open } from "@starlingdb/core";
import type { DatabaseClass } from "./database";
import { host } from "./host";
import type { Port } from "./protocol";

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
