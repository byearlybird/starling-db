// Both halves of syncing over HTTP, so that every server and client speaks the same protocol, which
// the README's "Syncing through a server" describes.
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
export function httpExchange(
  url: string | URL,
  headers: Record<string, string> = {},
): (request: SyncRequest) => Promise<SyncReply> {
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
