// The relay: one Durable Object for each secret, holding that person's tasks sealed. It's the same
// server as the tasks app's: syncing reads only each record's stamp, never what it holds, so the
// relay needs no key and never sees one.
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile, type SyncRequest } from "starlingdb/cloudflare";

type Env = { RELAYS: DurableObjectNamespace<Relay> };

export class Relay extends DurableObject<Env> {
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

  /** The records as this server holds them, for the app's "What the server sees". */
  records() {
    return this.db.changes().slice(0, 50);
  }

  /** A device's socket. Hibernatable: the object can sleep while sockets stay open. */
  async fetch() {
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server);
    return new Response(null, { status: 101, webSocket: client });
  }
}

/**
 * The access key: 16 bytes in base64url that a device derives from its secret. It names the
 * relay and lets a device use it, but the secret can't be worked out from it.
 */
const ACCESS_KEY = /^[A-Za-z0-9_-]{22}$/;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // Sockets cannot send headers from a browser, so the key comes in the query there.
    const key = url.searchParams.get("key") ?? request.headers.get("Authorization")?.replace(/^Bearer /, "");
    if (!key || !ACCESS_KEY.test(key)) return new Response("no access key", { status: 401 });
    const relay = env.RELAYS.get(env.RELAYS.idFromName(key));

    if (url.pathname === "/api/sync" && request.method === "POST") {
      return Response.json(await relay.sync(await request.json()));
    }
    if (url.pathname === "/api/records" && request.method === "GET") {
      return Response.json(await relay.records());
    }
    if (url.pathname === "/api/live" && request.headers.get("Upgrade") === "websocket") {
      return relay.fetch(request);
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
