import { DurableObject } from "cloudflare:workers";
import type { SyncReply, SyncRequest } from "@starlingdb/core";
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
 *
 * It keeps the database in two SQL tables, `starling_file` and `starling_pages`, and one key,
 * `starling_destroyed`, in the object's storage. Leave those names to it.
 *
 * @example
 * export class Tasks extends SyncedObject<Env> {
 *   addTask(id: string, title: string) {
 *     this.db.insert("tasks", id, { title, done: false });
 *     this.changed();
 *   }
 * }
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

  /** Whether `destroy` was called. A destroyed object holds nothing and syncs nothing. */
  get destroyed(): boolean {
    return this.ctx.storage.kv.get<boolean>(DESTROYED_KEY) ?? false;
  }

  /**
   * Answers one request of a device's sync. Returns `undefined` once the object is destroyed.
   * If the request changed the copy here, tells every open socket.
   *
   * @throws {DbError} What `Db.answerSync` throws, such as "version" for a request of a newer
   * protocol.
   */
  sync(request: SyncRequest): SyncReply | undefined {
    if (this.destroyed) return undefined;
    const before = this.db.root();
    const reply = this.db.answerSync(request);
    if (this.db.root() !== before) this.changed();
    return reply;
  }

  /**
   * Handles both kinds of request from a device.
   * A POST is one request of a sync. It is answered as JSON, with 410 once the object is destroyed,
   * or with 400 and the reason if it is not a sync request this copy can read.
   * A WebSocket upgrade opens the socket on which the device hears of changes.
   */
  async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade") === "websocket") return this.accept();
    // Once destroyed, the storage under `db` is gone. Answer 410 without reading the storage.
    if (this.destroyed) return handleSync(request, undefined);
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
   * If the object is destroyed, the socket is told so and then closed.
   */
  protected accept(...tags: string[]): Response {
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server, tags);
    if (this.destroyed) server.close(GONE_CLOSE_CODE, "destroyed");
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
   * Deletes everything held here, for good. It cannot be undone.
   * Every sync is refused from now on, and each device shows the database as gone. Each device
   * keeps its own copy.
   */
  async destroy(): Promise<void> {
    await this.ctx.storage.deleteAll();
    this.ctx.storage.kv.put(DESTROYED_KEY, true);
    for (const socket of this.ctx.getWebSockets()) socket.close(GONE_CLOSE_CODE, "destroyed");
  }
}

/** The key in the object's storage that records that `destroy` was called. */
const DESTROYED_KEY = "starling_destroyed";

declare const WebSocketPair: new () => Record<
  string,
  { send(message: string): void; close(code?: number, reason?: string): void }
>;
