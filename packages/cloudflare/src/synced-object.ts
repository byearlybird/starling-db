import { DurableObject } from "cloudflare:workers";
import { answerSync, type SyncReply, type SyncRequest } from "@starlingdb/core";
import { CHANGED, GONE_CLOSE_CODE, handleSync } from "@starlingdb/core/http";
import { Db } from "@starlingdb/core/wasm";
import { durableFile } from "./durable-file";

/** The first argument the runtime passes a Durable Object's constructor: its `DurableObjectState`. */
type State = ConstructorParameters<typeof DurableObject>[0];

/**
 * A Durable Object that holds a copy of a database and syncs it with devices.
 * Extend it, and add your server's own work as methods that read and write `this.db`.
 *
 * The object must be SQLite-backed (`new_sqlite_classes` in its migration).
 */
export class SyncedObject<Env = unknown> extends DurableObject<Env> {
  /** The server's copy of the database. Your own methods read and write it. */
  readonly db: Db;

  /**
   * `device` names this copy in the records it writes, just as a device's name does on a device.
   * No device may use the same name.
   */
  constructor(ctx: State, env: Env, device = "server") {
    super(ctx, env);
    // An object runs one call at a time, and `Db` is synchronous. So nothing comes between a
    // request's merge and its answer.
    this.db = new Db(durableFile(this.ctx.storage), device);
  }

  /** Whether `close` was called. A closed object holds nothing and syncs nothing. */
  get closed(): boolean {
    return this.ctx.storage.kv.get<boolean>("starling_closed") ?? false;
  }

  /**
   * Answers one request of a device's sync. Returns `undefined` once the object is closed.
   * If the request changed the copy here, tells every open socket.
   */
  sync(request: SyncRequest): SyncReply | undefined {
    if (this.closed) return undefined;
    const before = this.db.root();
    const reply = answerSync(this.db, request);
    if (this.db.root() !== before) this.changed();
    return reply;
  }

  /**
   * Handles both kinds of request from a device.
   * A POST is one request of a sync. It is answered as JSON, or with 410 once the object is closed.
   * A WebSocket upgrade opens the socket on which the device hears of changes.
   */
  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade") === "websocket") return this.accept();
    // Once closed, the storage under `db` is gone. Answer 410 without reading the storage.
    if (this.closed) return handleSync(request, undefined);
    const before = this.db.root();
    const response = await handleSync(request, this.db);
    if (this.db.root() !== before) this.changed();
    return response;
  }

  /**
   * Tells every device with an open socket that the copy here changed, so the devices sync.
   * `sync` calls it. Call it yourself after one of your methods writes to `db`.
   */
  protected changed(): void {
    for (const socket of this.ctx.getWebSockets()) socket.send(CHANGED);
  }

  /**
   * Accepts a device's socket and answers the upgrade.
   * The socket hibernates, so the object can sleep while sockets stay open.
   * `tags` label the socket, for example with whose it is, for `ctx.getWebSockets(tag)`.
   * If the object is closed, the socket is told so and then closed.
   */
  protected accept(...tags: string[]): Response {
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server, tags);
    if (this.closed) server.close(GONE_CLOSE_CODE, "closed");
    return new Response(null, { status: 101, webSocket: client } as ResponseInit);
  }

  /**
   * Runs when a device's socket closed, or answered this object closing it.
   * Finishes the close, so the socket doesn't linger half shut.
   */
  webSocketClose(socket: { close(code?: number, reason?: string): void }): void {
    try {
      socket.close();
    } catch {
      // Already closed.
    }
  }

  /**
   * Deletes everything held here, for good.
   * Every sync is refused from now on, and each device shows the database as gone.
   */
  async close(): Promise<void> {
    await this.ctx.storage.deleteAll();
    this.ctx.storage.kv.put("starling_closed", true);
    for (const socket of this.ctx.getWebSockets()) socket.close(GONE_CLOSE_CODE, "closed");
  }
}

declare const WebSocketPair: new () => Record<
  string,
  { send(message: string): void; close(code?: number, reason?: string): void }
>;
