// The "Sync through a server" guide shows the regions of this file. `bun run --filter docs check` checks their types.
import { Db, diskFile } from "@starlingdb/core/node";
import { handleSync, httpExchange } from "@starlingdb/core/http";
import { open } from "@starlingdb/core";
import type { Changed, DbError } from "@starlingdb/core";

declare function userIdOf(request: Request): Promise<string | undefined>;
declare const token: string;
declare function refresh(changed: Changed[]): void;
declare function signInAgain(): Promise<void>;
declare function showAsGone(): void;
declare const Bun: { serve(options: { port: number; fetch: typeof handle }): unknown };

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

async function handle(request: Request): Promise<Response> {
  const userId = await userIdOf(request); // your own sign-in check
  if (!userId) return new Response("Unauthorized", { status: 401 });
  return handleSync(request, copyFor(userId));
}
// #endregion

// #region node
import { createServer } from "node:http";

// Node's server gives you its own request and response objects. This turns them into a Request
// for `handle`, and its Response back.
createServer(async (incoming, outgoing) => {
  const chunks: Buffer[] = [];
  for await (const chunk of incoming) chunks.push(chunk);
  const headers = new Headers();
  for (const [name, value] of Object.entries(incoming.headers)) {
    if (typeof value === "string") headers.set(name, value);
  }
  const request = new Request(new URL(incoming.url ?? "/", "http://localhost"), {
    method: incoming.method,
    headers,
    body: incoming.method === "POST" ? new Uint8Array(Buffer.concat(chunks)) : null,
  });
  const response = await handle(request);
  outgoing.statusCode = response.status;
  response.headers.forEach((value, name) => outgoing.setHeader(name, value));
  outgoing.end(new Uint8Array(await response.arrayBuffer()));
}).listen(3000);
// #endregion

// #region bun
Bun.serve({ port: 3000, fetch: handle });
// #endregion

// #region shutdown
// Close every copy when the server stops. Closing makes each copy's last commit safe from a
// power failure.
process.on("SIGTERM", () => {
  for (const db of copies.values()) db.close();
  process.exit(0);
});
// #endregion

// #region device
const db = await open("app.starling", { device: "laptop" });
const exchange = httpExchange("https://example.com/sync", { Authorization: `Bearer ${token}` });
await db.sync(exchange, { onChange: (changed) => refresh(changed) });
// #endregion

// #region errors
try {
  await db.sync(exchange);
} catch (error) {
  const { code, status } = error as DbError;
  if (code === "gone") showAsGone();
  else if (status === 401) await signInAgain();
  else if (code !== "network" && code !== "http") throw error;
  // "network": offline. "http": the server is down. Sync again later.
}
// #endregion

export { handle };
