// Syncing over HTTP: what a device sends a server, and how the server answers. Both halves are
// here so that every server and every client speaks the same protocol. They use only the web's
// `fetch`, `Request` and `Response`, so they run in browsers, Node, Bun, Deno and Workers.
//
// - A device POSTs each request of a sync to the server's sync URL as JSON, and gets the reply
//   `answerSync` gives as JSON.
// - 410 says the server no longer has the database: the device stops syncing it.
// - Optionally, the server takes WebSockets at a "live" URL, and sends `CHANGED` on each when its
//   copy changed, so the device syncs. It closes them with `GONE_CLOSE_CODE`, a socket's 410.
//
//   // a server, in any runtime with `Request` and `Response`
//   const response = await handleSync(request, db);
//
//   // a device
//   await db.sync(httpExchange("/api/sync", { Authorization: `Bearer ${token}` }));
import type { Db, SyncReply, SyncRequest } from "./starlingdb.js";
import { answerSync } from "./sync";

/** What a server sends on a live socket when its copy changed. */
export const CHANGED = "changed";

/** The code a server closes a live socket with when it no longer has the database: 410, for a socket. */
export const GONE_CLOSE_CODE = 4410;

/** Thrown by `httpExchange` when the server answers 410: it no longer has the database. */
export class SyncGone extends Error {
  constructor() {
    super("the server no longer has this database");
    this.name = "SyncGone";
  }
}

/**
 * Answers one request of a device's sync on `db`. `undefined` for `db` answers 410: the server
 * no longer has the database.
 */
export async function handleSync(request: Request, db: Db<any> | undefined): Promise<Response> {
  if (request.method !== "POST") return new Response("POST a sync request", { status: 405 });
  if (!db) return new Response("gone", { status: 410 });
  return Response.json(answerSync(db, await request.json()));
}

/** The `exchange` for `db.sync` that POSTs each request to `url` with `headers`. Throws `SyncGone` on 410. */
export function httpExchange(url: string | URL, headers: Record<string, string> = {}): (request: SyncRequest) => Promise<SyncReply> {
  return async (request) => {
    const response = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...headers },
      body: JSON.stringify(request),
    });
    if (response.status === 410) throw new SyncGone();
    if (!response.ok) throw new Error(`sync failed: ${response.status} ${await response.text()}`);
    return response.json();
  };
}
