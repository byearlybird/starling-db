// The relay: one Durable Object for each sealed database, a person's home or a project, which it
// can't tell apart. It holds records it can't read, knows no people and keeps no member lists:
// whoever has a database's secret can derive its access key, and whoever has that key may sync.
//
// The one thing it adds to tasks-encrypted's relay is `close`: a project's members close its old
// relay when they move it to a new secret, to leave someone out.
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile, type SyncRequest } from "starlingdb/cloudflare";

type Env = { RELAYS: DurableObjectNamespace<Relay> };

export class Relay extends DurableObject<Env> {
  db = new Db(durableFile(this.ctx.storage), "server");

  get closed() {
    return this.ctx.storage.kv.get<boolean>("closed") ?? false;
  }

  /** One request of a device's `db.sync`; `undefined` once closed. Tells every open socket when it changed the copy here. */
  sync(request: SyncRequest) {
    if (this.closed) return undefined;
    const before = this.db.root();
    const reply = answerSync(this.db, request);
    if (this.db.root() !== before) {
      for (const socket of this.ctx.getWebSockets()) socket.send("changed");
    }
    return reply;
  }

  /** Deletes everything held here, and refuses every sync from now on. */
  async close() {
    await this.ctx.storage.deleteAll();
    this.ctx.storage.kv.put("closed", true);
    for (const socket of this.ctx.getWebSockets()) socket.close(4410, "closed");
  }

  /** A device's socket. Hibernatable: the object can sleep while sockets stay open. Once closed, it says so and hangs up. */
  async fetch() {
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server);
    if (this.closed) server.close(4410, "closed");
    return new Response(null, { status: 101, webSocket: client });
  }
}

/** An access key: 16 bytes in base64url, derived from a database's secret, which can't be worked out from it. */
const ACCESS_KEY = /^[A-Za-z0-9_-]{22}$/;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // Sockets cannot send headers from a browser, so the key comes in the query there.
    const key = url.searchParams.get("key") ?? request.headers.get("Authorization")?.replace(/^Bearer /, "");
    if (!key || !ACCESS_KEY.test(key)) return new Response("no access key", { status: 401 });
    const relay = env.RELAYS.get(env.RELAYS.idFromName(key));

    if (url.pathname === "/api/sync" && request.method === "POST") {
      const reply = await relay.sync(await request.json());
      return reply ? Response.json(reply) : new Response("closed", { status: 410 });
    }
    if (url.pathname === "/api/close" && request.method === "POST") {
      await relay.close();
      return new Response(null, { status: 204 });
    }
    if (url.pathname === "/api/live" && request.headers.get("Upgrade") === "websocket") {
      return relay.fetch(request);
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
