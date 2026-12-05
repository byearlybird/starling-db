// The page's side: the client for the app's database (see db.ts), which says how it's opened, and
// the hooks made from it. The worker line stays here: bundlers find a worker only by
// `new URL("…", import.meta.url)` in the app's own code.
import { createHooks } from "@starlingdb/react";
import { createClient } from "@starlingdb/worker";
import { accountKey } from "./account";
import { databases } from "./db";

export const account = accountKey();

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    // The library syncs after each write, and whenever the server says another device changed something.
    tasks: () => ({
      file: account, // one file for each account, so switching accounts never mixes their tasks
      sync: {
        url: "/api/sync",
        live: `/api/live?key=${account}`, // a browser's socket can't send headers, so the key goes in the query
        headers: { Authorization: `Bearer ${account}` },
      },
    }),
  },
});

export const { useDatabase, useQuery, useSyncStatus } = createHooks(client);
