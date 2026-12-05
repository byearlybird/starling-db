// The client for the app's tasks database, sealed, and the hooks made from it: `secret` seals every record before it leaves
// this browser. Beside the tasks app, the only change is `secret`, and that the server knows the
// tasks by a key derived from it (see `accessKey`).
import { createHooks } from "@starlingdb/react";
import { createClient } from "@starlingdb/worker";
import { databases } from "./db";
import { base64url, loadSecret } from "./secret";

export const secret = loadSecret();
// Worked out once, before the client is made, so opening the database needs no waiting.
const key = await accessKey(secret);

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    tasks: () => ({
      file: key, // named by the access key, so that switching secrets never mixes two people's tasks
      secret,
      sync: { url: "/api/sync", live: `/api/live?key=${key}`, headers: { Authorization: `Bearer ${key}` } },
    }),
  },
});

export const { useDatabase, useQuery, useSyncStatus } = createHooks(client);

/** The records as the server holds them, for "What the server sees". */
export async function serverRecords() {
  const response = await fetch("/api/records", { headers: { Authorization: `Bearer ${key}` } });
  return (await response.json()) as { collection: string; id: string; record: string }[];
}

/**
 * The key the server knows these tasks by, derived from the secret with HKDF. A device needs it
 * to use the relay at all, so a stranger can't fill it with junk, but it doesn't reveal the
 * secret, so the server can't open what it holds.
 */
async function accessKey(secret: Uint8Array): Promise<string> {
  const base = await crypto.subtle.importKey("raw", secret as Uint8Array<ArrayBuffer>, "HKDF", false, ["deriveBits"]);
  const info = new TextEncoder().encode("tasks relay access");
  const bits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info }, base, 128);
  return base64url(new Uint8Array(bits));
}
