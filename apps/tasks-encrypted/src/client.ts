import { importSecret } from "@starlingdb/core";
import { createHooks } from "@starlingdb/react";
import { createClient } from "@starlingdb/worker";
import { databases } from "./db";
import { base64url, loadSecret } from "./secret";

export const secret = loadSecret();
// Awaited here, because the client's openers must be synchronous.
const [key, sealingKey] = await Promise.all([accessKey(secret), importSecret(secret)]);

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
      file: `${key}.starling`, // Named by the access key, so that switching secrets never mixes two people's tasks.
      secret: sealingKey,
      sync: {
        url: "/api/sync",
        live: `/api/live?key=${key}`,
        headers: { Authorization: `Bearer ${key}` },
      },
    }),
  },
});

export const { useDatabase, useQuery, useSyncStatus } = createHooks(client);

export async function serverRecords() {
  const response = await fetch("/api/records", { headers: { Authorization: `Bearer ${key}` } });
  return (await response.json()) as { collection: string; id: string; record: string }[];
}

async function accessKey(secret: Uint8Array): Promise<string> {
  const base = await crypto.subtle.importKey(
    "raw",
    secret as Uint8Array<ArrayBuffer>,
    "HKDF",
    false,
    ["deriveBits"],
  );
  const info = new TextEncoder().encode("tasks relay access");
  const bits = await crypto.subtle.deriveBits(
    { name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info },
    base,
    128,
  );
  return base64url(new Uint8Array(bits));
}
