import { SyncedObject } from "@starlingdb/cloudflare";

type Env = { RELAYS: DurableObjectNamespace<Relay> };

export class Relay extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-shared-encrypted-relay"); // The name this copy writes under. No device may use the same name.
  }
}

// 16 bytes in base64url, derived from a database's secret.
const ACCESS_KEY = /^[A-Za-z0-9_-]{22}$/;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // A browser's socket cannot send headers, so for sockets the key comes in the query.
    const key =
      url.searchParams.get("key") ?? request.headers.get("Authorization")?.replace(/^Bearer /, "");
    if (!key || !ACCESS_KEY.test(key)) return new Response("no access key", { status: 401 });
    const relay = env.RELAYS.get(env.RELAYS.idFromName(key));

    if (url.pathname === "/api/sync" || url.pathname === "/api/live") return relay.fetch(request);
    if (url.pathname === "/api/close" && request.method === "POST") {
      await relay.destroy();
      return new Response(null, { status: 204 });
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
