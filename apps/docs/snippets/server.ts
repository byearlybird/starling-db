// The "Sync through a server" guide shows the regions of this file. `bun lint` checks their types.
import { sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/node";
import { open as openInBrowser } from "@byearlybird/starling-db/web";
import type { Changed, Db, Exchange } from "@byearlybird/starling-db";

declare function userIdOf(request: Request): Promise<string | undefined>;
declare const token: string;
declare function refresh(changed: Changed[]): void;
declare const Bun: { serve(options: { port: number; fetch: typeof handle }): unknown };

// #region server
// One copy for each user, opened on first use and kept open.
const copies = new Map<string, Db>();

function copyFor(userId: string): Db {
  let db = copies.get(userId);
  if (!db) {
    // Encoded, so that no ID can lead to another directory.
    db = open(`/data/${encodeURIComponent(userId)}.starling`);
    copies.set(userId, db);
  }
  return db;
}

async function handle(request: Request): Promise<Response> {
  const userId = await userIdOf(request); // your own sign-in check
  if (!userId) return new Response("Unauthorized", { status: 401 });
  return Response.json(copyFor(userId).answerSync(await request.json()));
}
// #endregion

// #region bun
Bun.serve({ port: 3000, fetch: handle });
// #endregion

// #region shutdown
// Close every copy when the server stops, which removes its lock file.
process.on("SIGTERM", () => {
  for (const db of copies.values()) db.close();
  process.exit(0);
});
// #endregion

const db = await openInBrowser("app.starling");
// #region device
const exchange: Exchange = async (request) => {
  const response = await fetch("https://example.com/sync", {
    method: "POST",
    headers: { Authorization: `Bearer ${token}` },
    body: JSON.stringify(request),
  });
  if (!response.ok) throw new Error(`Sync failed: ${response.status}`);
  return response.json();
};
await sync(db, exchange, { onChange: (changed) => refresh(changed) });
// #endregion
