import { SyncedObject } from "@starlingdb/cloudflare";

type Env = { ACCOUNTS: DurableObjectNamespace<Account> };

export class Account extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-server"); // The name this copy writes under. No device may use the same name.
  }
}

// 16 random bytes in base64url.
const ACCOUNT_KEY = /^[A-Za-z0-9_-]{22}$/;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // A browser's socket cannot send headers, so for sockets the key comes in the query.
    const key =
      url.searchParams.get("key") ?? request.headers.get("Authorization")?.replace(/^Bearer /, "");
    if (!key || !ACCOUNT_KEY.test(key)) return new Response("no account key", { status: 401 });
    const account = env.ACCOUNTS.get(env.ACCOUNTS.idFromName(key));

    if (url.pathname === "/api/sync" || url.pathname === "/api/live") return account.fetch(request);
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
