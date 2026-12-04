// The sync server: one Durable Object for each account, holding the account's copy of its tasks.
// Each device syncs with it, and keeps a WebSocket open to hear when another device changed it.
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile, type SyncRequest } from "starlingdb/cloudflare";

type Env = { ACCOUNTS: DurableObjectNamespace<Account> };

export class Account extends DurableObject<Env> {
  // The object's SQLite storage as the database's file. An object runs one call at a time and
  // `Db` is synchronous, so nothing comes between a request's merge and its answer.
  db = new Db(durableFile(this.ctx.storage), "server");

  /** One request of a device's `db.sync`. Tells every open socket when it changed the copy here. */
  sync(request: SyncRequest) {
    const before = this.db.root();
    const reply = answerSync(this.db, request);
    if (this.db.root() !== before) {
      for (const socket of this.ctx.getWebSockets()) socket.send("changed");
    }
    return reply;
  }

  /** A device's socket. Hibernatable: the object can sleep while sockets stay open. */
  async fetch() {
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server);
    return new Response(null, { status: 101, webSocket: client });
  }
}

/** An account key is 16 random bytes in base64url: whoever has it has the account. */
const ACCOUNT_KEY = /^[A-Za-z0-9_-]{22}$/;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // Sockets cannot send headers from a browser, so the key comes in the query there.
    const key = url.searchParams.get("key") ?? request.headers.get("Authorization")?.replace(/^Bearer /, "");
    if (!key || !ACCOUNT_KEY.test(key)) return new Response("no account key", { status: 401 });
    const account = env.ACCOUNTS.get(env.ACCOUNTS.idFromName(key));

    if (url.pathname === "/api/sync" && request.method === "POST") {
      return Response.json(await account.sync(await request.json()));
    }
    if (url.pathname === "/api/live" && request.headers.get("Upgrade") === "websocket") {
      return account.fetch(request);
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
