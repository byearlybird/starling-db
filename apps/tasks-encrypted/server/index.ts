import { recordText, SyncedObject } from "@starlingdb/cloudflare";

type Env = { RELAYS: DurableObjectNamespace<Relay> };

export class Relay extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-encrypted-relay"); // The name this copy writes under. No device may use the same name.
  }

  /** Up to 50 live records as the server holds them, each in its text encoding: sealed values, with their stamps. */
  records() {
    return this.db
      .collections()
      .flatMap((collection) =>
        this.db.query(collection, { limit: 50 }).map(({ id, values }) => {
          const stamps = this.db.stamps(collection, id) ?? {};
          const fields = Object.entries(values).map(([name, value]) => ({
            name,
            stamp: `${stamps[name].counter}.${stamps[name].device}`,
            json: JSON.stringify(value),
          }));
          return { collection, id, record: recordText(fields) };
        }),
      )
      .slice(0, 50);
  }
}

// 16 bytes in base64url, derived from the secret.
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
    if (url.pathname === "/api/records" && request.method === "GET") {
      return Response.json(await relay.records());
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
