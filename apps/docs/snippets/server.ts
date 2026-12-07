// The "Sync through a server" guide shows the regions of this file. `pnpm --filter docs check` checks their types.
import { Db, diskFile } from "@starlingdb/core/node";
import { handleSync, httpExchange, SyncGoneError, SyncHttpError } from "@starlingdb/core/http";
import { open } from "@starlingdb/core";

declare function userIdOf(request: Request): Promise<string | undefined>;
declare const token: string;
declare function signInAgain(): Promise<void>;
declare function showAsGone(): void;

// #region server
// One copy for each user, opened on first use and kept open.
const copies = new Map<string, Db>();

function copyFor(userId: string): Db {
  let db = copies.get(userId);
  if (!db) {
    // "server" is this copy's device name. No device may use the same name.
    db = new Db(diskFile(`/data/${userId}.starling`), "server");
    copies.set(userId, db);
  }
  return db;
}

// With Bun, call Bun.serve({ fetch: handle }). Any server that gives you a Request works the same way.
async function handle(request: Request): Promise<Response> {
  const userId = await userIdOf(request); // your own sign-in check
  if (!userId) return new Response("Unauthorized", { status: 401 });
  return handleSync(request, copyFor(userId));
}
// #endregion

// #region device
const db = await open("app.starling", { device: "laptop" });
const exchange = httpExchange("https://example.com/sync", { Authorization: `Bearer ${token}` });
const { changed } = await db.sync(exchange);
// #endregion

// #region errors
try {
  await db.sync(exchange);
} catch (error) {
  if (error instanceof SyncGoneError) showAsGone();
  else if (error instanceof SyncHttpError && error.status === 401) await signInAgain();
  else throw error; // Offline, or the server is down. Sync again later.
}
// #endregion

export { handle, changed };
