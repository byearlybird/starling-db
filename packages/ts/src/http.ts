// Both halves of syncing over HTTP, so that every server and client speaks the same protocol.
// The README's "Syncing through a server" section describes the protocol.
import type { Db, DbError, SyncReply, SyncRequest } from "./starlingdb.js";

/** The message a server sends on a live socket when its copy changed. */
export const CHANGED = "changed";

/** The code a server closes a live socket with when it no longer has the database. It is the socket version of HTTP 410. */
export const GONE_CLOSE_CODE = 4410;

/**
 * Thrown by `httpExchange` when the server answers with a status that is not a success. `status`
 * holds that status, so an app can tell a sign-in that ran out (401) from a server that is down
 * (503) without reading the message.
 *
 * @example
 * try {
 *   await db.sync(httpExchange(url, headers));
 * } catch (error) {
 *   if (error instanceof SyncHttpError && error.status === 401) await signInAgain();
 *   else throw error;
 * }
 */
export class SyncHttpError extends Error {
  /** The HTTP status the server answered with. */
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.name = "SyncHttpError";
    this.status = status;
  }
}

/**
 * Thrown by `httpExchange` when the server answers 410, meaning it no longer has the database.
 * Syncing again will not help. The device keeps its own copy.
 */
export class SyncGoneError extends SyncHttpError {
  constructor() {
    super(410, "the server no longer has this database");
    this.name = "SyncGoneError";
  }
}

/** The error codes that say the request is at fault, and not the server. */
const REQUEST_AT_FAULT = new Set(["invalid", "version"]);

/**
 * Answers one request of a device's sync, using `db`.
 * Pass `undefined` for `db` when the server no longer has the database. The answer is then 410.
 * A request that is not a sync request, or that speaks a newer protocol than this server knows,
 * is answered 400 with the reason as text. Anything else that fails is thrown.
 *
 * @example
 * // In a fetch handler, once the request is known to be allowed:
 * return handleSync(request, db);
 */
export async function handleSync(request: Request, db: Db<any> | undefined): Promise<Response> {
  if (request.method !== "POST") return new Response("POST a sync request", { status: 405 });
  if (!db) return new Response("gone", { status: 410 });
  let body: SyncRequest;
  try {
    body = await request.json();
  } catch {
    return new Response("a sync request must be JSON", { status: 400 });
  }
  try {
    return Response.json(db.answerSync(body));
  } catch (error) {
    const code = (error as Partial<DbError> | undefined)?.code;
    if (code && REQUEST_AT_FAULT.has(code)) {
      return new Response((error as Error).message, { status: 400 });
    }
    throw error;
  }
}

/** Headers to send with each sync request, or a function that gives them. */
export type SyncHeaders =
  | Record<string, string>
  | (() => Record<string, string> | Promise<Record<string, string>>);

/**
 * Returns the `exchange` for `db.sync` that POSTs each request to `url` with `headers`.
 * Pass a function for `headers` when they can change, such as a token that is renewed. It is
 * called before each request.
 *
 * @throws {SyncGoneError} When the server answers 410.
 * @throws {SyncHttpError} When the server answers with any other status that is not a success.
 * @example
 * await db.sync(httpExchange("/sync", async () => ({ Authorization: `Bearer ${await token()}` })));
 */
export function httpExchange(
  url: string | URL,
  headers: SyncHeaders = {},
): (request: SyncRequest) => Promise<SyncReply> {
  return async (request) => {
    const extra = typeof headers === "function" ? await headers() : headers;
    const response = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...extra },
      body: JSON.stringify(request),
    });
    if (response.status === 410) throw new SyncGoneError();
    if (!response.ok) {
      throw new SyncHttpError(
        response.status,
        `sync failed: ${response.status} ${await response.text()}`,
      );
    }
    return response.json();
  };
}
