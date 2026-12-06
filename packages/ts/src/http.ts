// Both halves of syncing over HTTP, so that every server and client speaks the same protocol.
// The README's "Syncing through a server" section describes the protocol.
import type { Db, SyncReply, SyncRequest } from "./starlingdb.js";
import { answerSync } from "./sync";

/** The message a server sends on a live socket when its copy changed. */
export const CHANGED = "changed";

/** The code a server closes a live socket with when it no longer has the database. It is the socket version of HTTP 410. */
export const GONE_CLOSE_CODE = 4410;

/** Thrown by `httpExchange` when the server answers 410, meaning it no longer has the database. */
export class SyncGone extends Error {
  constructor() {
    super("the server no longer has this database");
    this.name = "SyncGone";
  }
}

/**
 * Answers one request of a device's sync, using `db`.
 * Pass `undefined` for `db` when the server no longer has the database. The answer is then 410.
 */
export async function handleSync(request: Request, db: Db<any> | undefined): Promise<Response> {
  if (request.method !== "POST") return new Response("POST a sync request", { status: 405 });
  if (!db) return new Response("gone", { status: 410 });
  return Response.json(answerSync(db, await request.json()));
}

/** Returns the `exchange` for `db.sync` that POSTs each request to `url` with `headers`. Throws `SyncGone` on 410. */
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
