// The worker line stays in the app's own code. Bundlers find a worker only by
// `new URL("…", import.meta.url)` written there.
import { createHooks } from "@starlingdb/react";
import { createClient } from "@starlingdb/worker";
import { accountKey } from "./account";
import { databases } from "./db";

export const account = accountKey();

/**
 * The name of this browser's copy of the data, which stamps its writes. It is made once and kept,
 * so the copy has the same name every time.
 */
function deviceName(): string {
  let device = localStorage.getItem("starlingdb-device");
  if (!device) {
    device = crypto.randomUUID();
    localStorage.setItem("starlingdb-device", device);
  }
  return device;
}

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  device: deviceName(),
  open: {
    tasks: () => ({
      file: `${account}.starling`, // One file for each account, so switching accounts never mixes their tasks.
      sync: {
        url: "/api/sync",
        live: `/api/live?key=${account}`, // A browser's socket can't send headers, so the key goes in the query.
        headers: { Authorization: `Bearer ${account}` },
      },
    }),
  },
});

export const { useDatabase, useQuery, useSyncStatus } = createHooks(client);
