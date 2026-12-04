// The worker's side: opens the databases the page asks for, runs their methods, and
// keeps each in sync with its server. `serve` (serve.ts) runs this on OPFS; tests run it in memory.
import { sealed, type SealedDb, type SharedDb, type SyncReply, type SyncRequest } from "starlingdb";
import { methodNames, type Database, type DatabaseClass } from "./database.js";
import type { OpenOptions, Port, SyncStatus, ToPage, ToWorker } from "./protocol.js";

/** Where databases live: OPFS in a browser, memory in tests. */
export type Storage = {
  open(file: string, device: string): Promise<SharedDb>;
  remove(file: string): Promise<void>;
};

type Db = SharedDb | SealedDb;

/** `tx`, calling `wrote` the first time anything writes through it. */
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

/** The server said it no longer has the database. */
class Gone extends Error {}

/** How long to wait before opening a live socket again. */
const RECONNECT_MS = 3000;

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
        // Both files a database may have, whichever are there: no secret is needed to delete.
        for (const file of filesOf(data.file, true)) await storage.remove(file);
        post({ type: "result", id: data.id, value: undefined });
        return;
      }
      const database = opened.get(data.handle);
      if (!database) throw new Error("that database was closed");
      post({ type: "result", id: data.id, value: await database.handle(data) });
      if (data.type === "close") opened.delete(data.handle);
    } catch (error) {
      post({ type: "error", id: data.id, message: error instanceof Error ? error.message : String(error) });
    }
  };
}

/** A database's files: its own, and the sealed mirror a sealed one keeps. */
function filesOf(file: string, sealed: boolean): string[] {
  return sealed ? [`${file}.starling`, `${file}.sealed`] : [`${file}.starling`];
}

/** One database the page opened: its files, its class, and its sync. */
class Opened {
  private readonly db: Promise<Db>;
  /** The class whose methods the page calls; `undefined` if no class has the name. */
  private readonly kind?: new (tx: unknown) => Database<any>;
  private readonly methods: string[] = [];
  private readonly files: string[];
  /** Other tabs that have the same file open hear of writes here through this, and this of theirs. */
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
    this.db.catch(() => {}); // a call made on it says why it didn't open
    this.tabs = new BroadcastChannel(`starlingdb-worker:${file}`);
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
    if (!this.methods.includes(message.name)) throw new Error(`"${message.name}" is not a method of "${this.options.database}"`);
    let wrote = false;
    const result = await db.transaction((tx) => {
      // A new instance for each call, with the call's transaction: nothing of one call is left for the next.
      const instance = new kind(noting(tx, () => (wrote = true))) as unknown as Record<string, (...args: unknown[]) => unknown>;
      const result = instance[message.name](...message.args);
      if (result instanceof Promise) throw new Error(`${message.name} is async: a database's methods run in a transaction, which is synchronous`);
      return result;
    });
    if (wrote) {
      this.changed(true);
      this.sync().catch(() => {});
    }
    return result;
  }

  /** Tells the page; and, for a write here, the other tabs. */
  private changed(here: boolean) {
    if (this.closed) return;
    this.post({ type: "changed", handle: this.options.handle });
    if (here) this.tabs.postMessage("changed");
  }

  private status(status: SyncStatus) {
    if (!this.closed) this.post({ type: "status", handle: this.options.handle, status });
  }

  // ---- syncing ----

  /** Syncs with the server. Called while syncing, it syncs again once that's done, and resolves after. */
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
        const { changed } = await (await this.db).sync((request) => this.exchange(request));
        if (changed.length) this.changed(true);
      } while (this.again && !this.closed);
      this.status("synced");
    } catch (error) {
      // Offline, or the server is down: what was written waits here, and goes with the next sync.
      if (error instanceof Gone) this.stop();
      else this.status("offline");
      throw error;
    }
  }

  private async exchange(request: SyncRequest): Promise<SyncReply> {
    const { url, headers } = this.options.sync!;
    const response = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...headers },
      body: JSON.stringify(request),
    });
    if (response.status === 410) throw new Gone("the server no longer has this database");
    if (!response.ok) throw new Error(`sync failed: ${response.status} ${await response.text()}`);
    return response.json();
  }

  /**
   * Keeps a socket open to the server, which says "changed" when another device synced something
   * new. It syncs when the socket opens too, to catch up on what happened while it was closed.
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
      if (event.code === 4410) return this.stop(); // the server's way to say 410 on a socket
      this.status("offline");
      setTimeout(() => this.listen(), RECONNECT_MS);
    };
  }

  /** The server no longer has the database: stop syncing it, and say so. */
  private stop() {
    if (this.gone) return;
    this.gone = true;
    this.socket?.close();
    this.status("gone");
  }

  // ---- closing ----

  private async close(destroy: boolean) {
    this.closed = true;
    this.socket?.close();
    this.tabs.close();
    await (await this.db.catch(() => undefined))?.close();
    if (destroy) for (const file of this.files) await this.storage.remove(file);
  }
}
