// Declares the parts of the Workers runtime that synced-object.ts uses, so this package builds
// without Cloudflare's own types. An app that imports `@starlingdb/cloudflare` has Cloudflare's
// types, and they replace these.
declare module "cloudflare:workers" {
  import type { SqlStorage } from "./durable-file";

  type Socket = { send(message: string): void; close(code?: number, reason?: string): void };

  export abstract class DurableObject<Env = unknown> {
    protected ctx: {
      storage: {
        sql: SqlStorage;
        kv: { get<T>(key: string): T | undefined; put(key: string, value: unknown): void };
        deleteAll(): Promise<void>;
      };
      acceptWebSocket(socket: Socket, tags?: string[]): void;
      getWebSockets(tag?: string): Socket[];
    };
    protected env: Env;
    constructor(ctx: unknown, env: Env);
  }
}
