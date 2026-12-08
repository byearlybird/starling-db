import type { SealedDb, SharedDb } from "@starlingdb/core";
import { GONE_CLOSE_CODE, httpExchange, SyncGoneError } from "@starlingdb/core/http";
import type { SyncFetch } from "@starlingdb/core/http";
import type { DatabaseDefinition } from "./database";
import type { OpenOptions, Port, SyncStatus, ToPage, ToWorker } from "./protocol";

type Db = SharedDb | SealedDb;

/** Where databases are stored: OPFS in a browser, memory in tests. */
export type Storage = {
  /** Opens the database in `file`. With a `secret`, it is sealed, and keeps its mirror in `<file>.sealed`. */
  open(file: string, options: { device: string; secret?: Uint8Array }): Promise<Db>;
  remove(file: string): Promise<void>;
};

function noting<T extends object>(tx: T, wrote: () => void): T {
  return new Proxy(tx, {
    get(target, name) {
      const value = Reflect.get(target, name, target);
      if (typeof value !== "function") return value;
      if (name === "insert" || name === "update" || name === "delete") {
        return (...args: unknown[]) => {
          const result = value.apply(target, args);
          wrote();
          return result;
        };
      }
      return value.bind(target);
    },
  });
}

const RECONNECT_MS = 3000;

/**
 * Answers the client on the other end of `port`.
 * `open` gets no answer. So a database that fails to open fails its first call instead.
 */
export function host(port: Port, databases: Record<string, DatabaseDefinition>, storage: Storage) {
  const opened = new Map<number, Opened>();
  const post = (message: ToPage) => port.postMessage(message);
  const fetching = new Map<
    number,
    { resolve(response: Response): void; reject(error: Error): void }
  >();
  let nextFetch = 0;
  const fetchOnPage: SyncFetch = (url, init) =>
    new Promise((resolve, reject) => {
      const id = ++nextFetch;
      fetching.set(id, { resolve, reject });
      post({ type: "fetch", id, url, init });
    });

  port.onmessage = async ({ data }: MessageEvent<ToWorker>) => {
    if (data.type === "fetched" || data.type === "fetch-failed") {
      const call = fetching.get(data.id);
      fetching.delete(data.id);
      if (data.type === "fetch-failed") call?.reject(new TypeError(data.message));
      // A status such as 204 can't have a body, even an empty one.
      else
        call?.resolve(new Response(data.body === "" ? null : data.body, { status: data.status }));
      return;
    }
    if (data.type === "open") {
      const send = data.fetchOnPage ? fetchOnPage : undefined;
      opened.set(data.handle, new Opened(data, databases[data.database], storage, post, send));
      return;
    }
    try {
      if (data.type === "remove") {
        // Remove every file a database may have, whichever exist. Deleting needs no secret.
        for (const file of filesOf(data.file)) await storage.remove(file);
        post({ type: "result", id: data.id, value: undefined });
        return;
      }
      const database = opened.get(data.handle);
      if (!database) throw new Error("that database was closed");
      post({ type: "result", id: data.id, value: await database.handle(data) });
      if (data.type === "close") opened.delete(data.handle);
    } catch (error) {
      // An error is rebuilt on the page. Its `code` (a database's) and `status` (a sync's) go
      // with it, so the page can tell errors apart the way the worker could.
      const { code, status } = (error ?? {}) as { code?: unknown; status?: unknown };
      post({
        type: "error",
        id: data.id,
        message: error instanceof Error ? error.message : String(error),
        ...(typeof code === "string" && { code }),
        ...(typeof status === "number" && { status }),
      });
    }
  };
}

/** Every file a database named `file` may have: the database and its sealed mirror. */
function filesOf(file: string): string[] {
  return [`${file}.starling`, `${file}.starling.sealed`];
}

class Opened {
  private readonly db: Promise<Db>;
  /** The channel to other tabs that have the same file open. Each side hears of the other's writes through it. */
  private readonly tabs: BroadcastChannel;
  private closed = false;
  private socket?: WebSocket;
  private pollTimer?: ReturnType<typeof setTimeout>;
  private running?: Promise<void>;
  private again = false;
  private gone = false;

  constructor(
    private readonly options: OpenOptions & { handle: number; database: string; device: string },
    /** The definition whose queries and mutators the page calls. `undefined` if none has the name. */
    private readonly kind: DatabaseDefinition | undefined,
    private readonly storage: Storage,
    private readonly post: (message: ToPage) => void,
    private readonly send: SyncFetch | undefined,
  ) {
    const { file, secret, device } = options;
    this.db = (async () => {
      if (!kind) throw new Error(`no database is named "${options.database}": add it to serve()`);
      return storage.open(`${file}.starling`, { device, secret });
    })();
    this.db.catch(() => {}); // Not lost: the first call on it reports why it didn't open.
    this.tabs = new BroadcastChannel(`@starlingdb/worker:${file}`);
    this.tabs.onmessage = () => this.changed(false);
    if (options.sync) {
      this.status("syncing");
      if (options.sync.live) this.listen();
      else this.sync().catch(() => {});
    }
  }

  async handle(
    message: Exclude<ToWorker, { type: "open" | "remove" | "fetched" | "fetch-failed" }>,
  ): Promise<unknown> {
    if (message.type === "sync") return this.sync();
    if (message.type === "close") return this.close(message.destroy);
    const db = await this.db;
    const { group, name } = message;
    const what = group === "queries" ? "query" : "mutator";
    const run = Object.hasOwn(this.kind![group], name) ? this.kind![group][name] : undefined;
    if (!run) throw new Error(`"${name}" is not a ${what} of "${this.options.database}"`);
    let wrote = false;
    const result = await db.transaction((tx) => {
      const noted = noting(tx, () => {
        // Thrown inside the transaction, so the write is rolled back.
        if (group === "queries") throw new Error(`${name} is a query, so it can't write`);
        wrote = true;
      });
      const result = run(noted, ...message.args);
      if (result instanceof Promise)
        throw new Error(`${name} is async: a ${what} runs in a transaction, which is synchronous`);
      return result;
    });
    if (wrote) {
      this.changed(true);
      this.sync().catch(() => {});
    }
    return result;
  }

  /** Tells the page of a change. For a write in this tab, also tells the other tabs. */
  private changed(here: boolean) {
    if (this.closed) return;
    this.post({ type: "changed", handle: this.options.handle });
    if (here) this.tabs.postMessage("changed");
  }

  private status(status: SyncStatus) {
    if (!this.closed) this.post({ type: "status", handle: this.options.handle, status });
  }

  /**
   * Syncs with the server. If called during a sync, it syncs again once that sync is done, and
   * resolves after the second one.
   */
  sync(): Promise<void> {
    if (!this.options.sync || this.gone || this.closed) return Promise.resolve();
    if (this.running) {
      this.again = true;
      return this.running;
    }
    this.running = this.rounds().finally(() => {
      this.running = undefined;
      this.pollLater();
    });
    return this.running;
  }

  private async rounds() {
    this.status("syncing");
    try {
      do {
        this.again = false;
        const { url, headers } = this.options.sync!;
        const { changed } = await (await this.db).sync(httpExchange(url, headers, this.send));
        if (changed.length) this.changed(true);
      } while (this.again && !this.closed);
      this.status("synced");
    } catch (error) {
      if (error instanceof SyncGoneError) this.stop();
      // Offline, or the server is down. What was written waits here and goes with the next sync.
      else this.status("offline");
      throw error;
    }
  }

  /**
   * Keeps a socket open to the server. The server says "changed" when another device synced
   * something new.
   * It also syncs when the socket opens, to catch up on what happened while the socket was closed.
   */
  private listen() {
    if (this.closed || this.gone) return;
    const url = new URL(this.options.sync!.live!, location.href);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const socket = (this.socket = new WebSocket(url));
    socket.onopen = () => this.sync().catch(() => {});
    socket.onmessage = () => this.sync().catch(() => {});
    socket.onclose = (event) => {
      if (this.closed) return;
      if (event.code === GONE_CLOSE_CODE) return this.stop();
      this.status("offline");
      setTimeout(() => this.listen(), RECONNECT_MS);
    };
  }

  /** Called when any sync ends, so polling only fills the gaps between syncs. */
  private pollLater() {
    const ms = this.options.sync?.pollMs;
    if (ms === undefined || this.closed || this.gone) return;
    clearTimeout(this.pollTimer);
    this.pollTimer = setTimeout(() => {
      if (!this.running) this.sync().catch(() => {});
    }, ms);
  }

  private stop() {
    if (this.gone) return;
    this.gone = true;
    clearTimeout(this.pollTimer);
    this.socket?.close();
    this.status("gone");
  }

  private async close(destroy: boolean) {
    this.closed = true;
    clearTimeout(this.pollTimer);
    this.socket?.close();
    this.tabs.close();
    await (await this.db.catch(() => undefined))?.close();
    if (destroy) for (const file of filesOf(this.options.file)) await this.storage.remove(file);
  }
}
