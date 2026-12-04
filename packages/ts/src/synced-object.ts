// The server's half of syncing, as a Durable Object to extend: it holds one database's copy,
// answers each device's sync, and tells the devices with a socket open when the copy changed.
// It speaks what starlingdb-worker's `sync` option expects of a server.
//
//   import { SyncedObject } from "starlingdb/cloudflare";
//
//   export class Account extends SyncedObject<Env> {}
//
//   // in the Worker, once it knows which object the request is for:
//   if (url.pathname === "/api/sync" || url.pathname === "/api/live") return account.fetch(request);
//
// The Worker decides who may reach which object; the object does the rest.
import { DurableObject } from "cloudflare:workers";
import { durableFile } from "./durable-file.js";
import { Db } from "./starlingdb.js";
import { answerSync, type SyncReply, type SyncRequest } from "./sync.js";

/** What the runtime passes a Durable Object's constructor first: its `DurableObjectState`. */
type State = ConstructorParameters<typeof DurableObject>[0];

/** The close code that tells a device's socket what 410 tells its sync: the database is gone. */
const GONE = 4410;

/**
 * A Durable Object that holds a database's copy and syncs it with devices. Extend it, and add
 * what the app's server does with the copy as methods, which read and write `this.db`.
 *
 * The object must be SQLite-backed (`new_sqlite_classes` in its migration).
 */
export class SyncedObject<Env = unknown> extends DurableObject<Env> {
  /** The copy, for methods of your own to read and write. */
  readonly db: Db;

  /**
   * `ctx` and `env` are what the runtime gives a Durable Object's constructor. `device` names
   * this copy in the records it writes, as a device's name does on a device: no device may
   * share it. To give it another name than "server", write a constructor that passes one:
   *
   *   constructor(ctx: DurableObjectState, env: Env) {
   *     super(ctx, env, "tasks-server");
   *   }
   */
  constructor(ctx: State, env: Env, device = "server") {
    super(ctx, env);
    // The object's SQLite storage as the database's file. An object runs one call at a time and
    // `Db` is synchronous, so nothing comes between a request's merge and its answer.
    this.db = new Db(durableFile(this.ctx.storage), device);
  }

  /** Whether `close` was called: the object holds nothing, and syncs nothing. */
  get closed(): boolean {
    return this.ctx.storage.kv.get<boolean>("starling_closed") ?? false;
  }

  /**
   * One request of a device's sync, and its answer; `undefined` once closed. Tells every open
   * socket if it changed the copy here.
   */
  sync(request: SyncRequest): SyncReply | undefined {
    if (this.closed) return undefined;
    const before = this.db.root();
    const reply = answerSync(this.db, request);
    if (this.db.root() !== before) this.changed();
    return reply;
  }

  /**
   * Both of a device's requests: a POST is one request of a sync, answered as JSON, or with 410
   * once closed; a WebSocket upgrade is the socket it hears of changes on.
   */
  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade") === "websocket") return this.accept();
    if (request.method !== "POST") return new Response("POST a sync request, or open a WebSocket", { status: 405 });
    const reply = this.sync(await request.json());
    return reply ? Response.json(reply) : new Response("closed", { status: 410 });
  }

  /**
   * Tells every device with a socket open that the copy here changed, so they sync. `sync` calls
   * it; call it after a method of yours writes to `db`.
   */
  protected changed(): void {
    for (const socket of this.ctx.getWebSockets()) socket.send("changed");
  }

  /**
   * Accepts a device's socket, and answers the upgrade. It hibernates: the object can sleep while
   * sockets stay open. `tags` name it, as for whose it is, for `ctx.getWebSockets(tag)`. Once
   * closed, the socket is told so and hung up on.
   */
  protected accept(...tags: string[]): Response {
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server, tags);
    if (this.closed) server.close(GONE, "closed");
    return new Response(null, { status: 101, webSocket: client } as ResponseInit);
  }

  /** A device's socket closed, or answered this object closing it: finishes the close, so it doesn't linger half shut. */
  webSocketClose(socket: { close(code?: number, reason?: string): void }): void {
    try {
      socket.close();
    } catch {
      // closed already
    }
  }

  /**
   * Deletes everything held here, for good: every sync is refused from now on, and each device
   * shows the database as gone.
   */
  async close(): Promise<void> {
    await this.ctx.storage.deleteAll();
    this.ctx.storage.kv.put("starling_closed", true);
    for (const socket of this.ctx.getWebSockets()) socket.close(GONE, "closed");
  }
}

declare const WebSocketPair: new () => Record<string, { send(message: string): void; close(code?: number, reason?: string): void }>;
