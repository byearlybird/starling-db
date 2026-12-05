// The relay: one Durable Object for each secret, holding that person's tasks sealed. It's the same
// server as the tasks app's: syncing reads only the stamp of each field, never what it holds, so the
// relay needs no key and never sees one.
import { SyncedObject } from "@starlingdb/cloudflare";

type Env = { RELAYS: DurableObjectNamespace<Relay> };

/** A person's tasks, sealed. `SyncedObject` answers each device's sync, and tells the others' sockets of a change. */
export class Relay extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-encrypted-relay"); // the name this copy writes under: no device may share it
  }

  /** The records as this server holds them, for the app's "What the server sees". */
  records() {
    return this.db.changes().slice(0, 50);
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

    // A sync is a POST, and the socket an upgrade: the object answers both.
    if (url.pathname === "/api/sync" || url.pathname === "/api/live") return relay.fetch(request);
    if (url.pathname === "/api/records" && request.method === "GET") {
      return Response.json(await relay.records());
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
