import { sealed, type SealedDb, type SharedDb } from "@starlingdb/core";
import { GONE_CLOSE_CODE, httpExchange, SyncGone } from "@starlingdb/core/http";
import { methodNames, type Database, type DatabaseClass } from "./database";
import type { OpenOptions, Port, SyncStatus, ToPage, ToWorker } from "./protocol";

/** Where databases are stored: OPFS in a browser, memory in tests. */
export type Storage = {
  open(file: string, device: string): Promise<SharedDb>;
  remove(file: string): Promise<void>;
};

type Db = SharedDb | SealedDb;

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
export function host(port: Port, databases: Record<string, DatabaseClass>, storage: Storage) {
  const opened = new Map<number, Opened>();
  const post = (message: ToPage) => port.postMessage(message);

  port.onmessage = async ({ data }: MessageEvent<ToWorker>) => {
    if (data.type === "open") {
      opened.set(data.handle, new Opened(data, databases[data.database], storage, post));
      return;
    }
    try {
      if (data.type === "remove") {
        // Remove both files a database may have, whichever exist. Deleting needs no secret.
        for (const file of filesOf(data.file, true)) await storage.remove(file);
        post({ type: "result", id: data.id, value: undefined });
        return;
      }
      const database = opened.get(data.handle);
      if (!database) throw new Error("that database was closed");
      post({ type: "result", id: data.id, value: await database.handle(data) });
      if (data.type === "close") opened.delete(data.handle);
    } catch (error) {
      post({
        type: "error",
        id: data.id,
        message: error instanceof Error ? error.message : String(error),
      });
    }
  };
}

function filesOf(file: string, sealed: boolean): string[] {
  return sealed ? [`${file}.starling`, `${file}.sealed`] : [`${file}.starling`];
}

class Opened {
  private readonly db: Promise<Db>;
  /** The class whose methods the page calls. `undefined` if no class has the name. */
  private readonly kind?: new (tx: unknown) => Database<any>;
  private readonly methods: string[] = [];
  private readonly files: string[];
  /** The channel to other tabs that have the same file open. Each side hears of the other's writes through it. */
  private readonly tabs: BroadcastChannel;
  private closed = false;
  private socket?: WebSocket;
  private running?: Promise<void>;
  private again = false;
  private gone = false;

  constructor(
    private readonly options: OpenOptions & { handle: number; database: string; device: string },
    kind: DatabaseClass | undefined,
    private readonly storage: Storage,
    private readonly post: (message: ToPage) => void,
  ) {
    const { file, secret, device } = options;
    const files = (this.files = filesOf(file, !!secret));
    if (kind) {
      this.kind = kind as unknown as new (tx: unknown) => Database<any>;
      this.methods = methodNames(kind);
    }
    this.db = (async () => {
      if (!kind) throw new Error(`no database is named "${options.database}": add it to serve()`);
      const app = await storage.open(files[0], device);
      return secret ? sealed(app, await storage.open(files[1], device), secret) : app;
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

  async handle(message: Exclude<ToWorker, { type: "open" | "remove" }>): Promise<unknown> {
    if (message.type === "sync") return this.sync();
    if (message.type === "close") return this.close(message.destroy);
    const db = await this.db;
    const kind = this.kind!;
    if (!this.methods.includes(message.name))
      throw new Error(`"${message.name}" is not a method of "${this.options.database}"`);
    let wrote = false;
    const result = await db.transaction((tx) => {
      const instance = new kind(noting(tx, () => (wrote = true))) as unknown as Record<
        string,
        (...args: unknown[]) => unknown
      >;
      const result = instance[message.name](...message.args);
      if (result instanceof Promise)
        throw new Error(
          `${message.name} is async: a database's methods run in a transaction, which is synchronous`,
        );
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
    this.running = this.rounds().finally(() => (this.running = undefined));
    return this.running;
  }

  private async rounds() {
    this.status("syncing");
    try {
      do {
        this.again = false;
        const { url, headers } = this.options.sync!;
        const { changed } = await (await this.db).sync(httpExchange(url, headers));
        if (changed.length) this.changed(true);
      } while (this.again && !this.closed);
      this.status("synced");
    } catch (error) {
      if (error instanceof SyncGone) this.stop();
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

  private stop() {
    if (this.gone) return;
    this.gone = true;
    this.socket?.close();
    this.status("gone");
  }

  private async close(destroy: boolean) {
    this.closed = true;
    this.socket?.close();
    this.tabs.close();
    await (await this.db.catch(() => undefined))?.close();
    if (destroy) for (const file of this.files) await this.storage.remove(file);
  }
}
