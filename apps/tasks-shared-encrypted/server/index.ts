// The relay: one Durable Object for each sealed database, a person's home or a project, which it
// can't tell apart. It holds records it can't read, knows no people and keeps no member lists:
// whoever has a database's secret can derive its access key, and whoever has that key may sync.
//
// The one thing it adds to tasks-encrypted's relay is `close`: a project's members close its old
// relay when they move it to a new secret, to leave someone out.
import { SyncedObject } from "@starlingdb/cloudflare";

type Env = { RELAYS: DurableObjectNamespace<Relay> };

/**
 * A sealed database. `SyncedObject` answers each device's sync and tells the others' sockets of a
 * change; its `close` deletes what's held, and has every device see the database as gone.
 */
export class Relay extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-shared-encrypted-relay"); // the name this copy writes under: no device may share it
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

    // A sync is a POST, and the socket an upgrade: the object answers both, and says so once it's closed.
    if (url.pathname === "/api/sync" || url.pathname === "/api/live") return relay.fetch(request);
    if (url.pathname === "/api/close" && request.method === "POST") {
      await relay.close();
      return new Response(null, { status: 204 });
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
