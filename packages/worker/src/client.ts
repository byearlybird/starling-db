// The page's side: starts the worker, and gives each database it opens as an object whose methods
// are its class's, each an async call to the worker.
import { methodNames, type DatabaseClass } from "./database.js";
import type { OpenOptions, Port, SyncStatus, ToPage, ToWorker } from "./protocol.js";

/** A method as the page calls it: async, as it runs in the worker. */
type Remote<F> = F extends (...args: infer Args) => infer R ? (...args: Args) => Promise<R> : never;

/** A class's public methods, as the page calls them. */
type Methods<C> = { [K in keyof C as C[K] extends (...args: any[]) => unknown ? K : never]: Remote<C[K]> };

/** A database the page opened: its class's methods, and these. */
export type Controls = {
  /** Whether it's in step with its server; `undefined` if it doesn't sync. */
  readonly status: SyncStatus | undefined;
  /** Calls `listener` after every change: from a method that wrote, in any tab, or from a sync. Returns a function that stops it. */
  onChange(listener: () => void): () => void;
  onStatus(listener: (status: SyncStatus) => void): () => void;
  /** Syncs now, and resolves once in step; rejects if the server can't be reached. */
  sync(): Promise<void>;
  /**
   * Closes it in this tab, once every `open` of it has closed: opening the same file again gives
   * the same handle. Its calls reject after.
   */
  close(): Promise<void>;
  /** Closes it, for everyone in this tab who opened it, and deletes its files from this browser. */
  destroy(): Promise<void>;
};

/** A database of the class `C`, as the page has it: `Handle<typeof Tasks>`. */
export type Handle<C extends DatabaseClass> = Methods<InstanceType<C>> & Controls;

/** The status to show for every database together: the worst of theirs. */
export type OverallStatus = Exclude<SyncStatus, "gone">;

/**
 * How each database is opened: a function from what the app passes to `open`, to its options.
 * It takes one argument at most: several values go in an object.
 */
export type Openers<Databases> = { [K in keyof Databases]: (arg?: any) => OpenOptions };

/** What `createClient` gives: the page's way to its databases. Each is named by its opener's argument. */
export type Client<Databases extends Record<string, DatabaseClass>, Open extends Openers<Databases> = Openers<Databases>> = {
  /**
   * Opens a database of the class `database` names in `databases`, as its opener says. The
   * handle can be used at once: calls wait until it's open. Opening a file that's open already
   * gives the same handle, and counts: it closes when each `open` has closed.
   */
  open<K extends keyof Databases & string>(database: K, ...arg: Parameters<Open[K]>): Handle<Databases[K]>;
  /**
   * Deletes a database's files from this browser, sealed or not, closing it first if it's open
   * in this tab.
   */
  remove<K extends keyof Databases & string>(database: K, ...arg: Parameters<Open[K]>): Promise<void>;
  /** The name of the file a database is kept in, as its opener says: two that give the same name are one database. */
  file<K extends keyof Databases & string>(database: K, ...arg: Parameters<Open[K]>): string;
  /** The worst status of the open databases that sync: what to show as the app's. */
  readonly status: OverallStatus;
  onStatus(listener: (status: OverallStatus) => void): () => void;
  /** Calls `listener` after any open database changed. */
  onChange(listener: () => void): () => void;
  /** Closes every database, and stops the worker. */
  close(): Promise<void>;
};

/**
 * The page's way to its databases, in a worker that must `serve` the same `databases`. `open`
 * says once, for each, how it's opened: its file, and how it syncs. Nothing starts until a
 * database is opened, so a client can be made as its module loads, and imported where it's used.
 *
 *   export const client = createClient(databases, {
 *     worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
 *     open: {
 *       tasks: () => ({ file: "tasks", sync: { url: "/api/sync" } }),
 *       project: (id: string) => ({ file: `project-${id}` }),
 *     },
 *   });
 *   const tasks = client.open("tasks");            // with `databases = { tasks: Tasks, project: Project }`
 *   await tasks.add("Buy milk");
 *   const project = client.open("project", id);
 *
 * `worker` stays in the app's code: bundlers find a worker only by `new URL("…", import.meta.url)`.
 * `device` names this browser's copy of the data in its writes; by default it's a random ID kept
 * in localStorage.
 */
export function createClient<Databases extends Record<string, DatabaseClass>, Open extends Openers<Databases>>(
  databases: Databases,
  options: { worker: () => Port; device?: string; open: Open },
): Client<Databases, Open> {
  const device = options.device ?? deviceId();
  let worker: Port | undefined;
  let nextId = 0;
  const waiting = new Map<number, { resolve: (value: any) => void; reject: (error: Error) => void }>();
  const handles = new Map<number, HandleState>();
  const statusListeners = new Set<(status: OverallStatus) => void>();
  const changeListeners = new Set<() => void>();
  /** Each open handle, by database and file, with how many opens it has. */
  const shared = new Map<string, { db: Handle<any>; opens: number; shut: () => Promise<void> }>();
  let overall: OverallStatus = "synced";

  function post(message: ToWorker) {
    if (!worker) {
      worker = options.worker();
      worker.onmessage = ({ data }: MessageEvent<ToPage>) => receive(data);
    }
    worker.postMessage(message);
  }

  function request(message: WithoutId<Extract<ToWorker, { id: number }>>): Promise<any> {
    const id = ++nextId;
    return new Promise((resolve, reject) => {
      waiting.set(id, { resolve, reject });
      post({ ...message, id } as ToWorker);
    });
  }

  function receive(message: ToPage) {
    if (message.type === "result" || message.type === "error") {
      const call = waiting.get(message.id);
      waiting.delete(message.id);
      if (message.type === "result") call?.resolve(message.value);
      else call?.reject(new Error(message.message));
      return;
    }
    const handle = handles.get(message.handle);
    if (!handle) return;
    if (message.type === "changed") {
      for (const listener of handle.changeListeners) listener();
      for (const listener of changeListeners) listener();
    } else {
      handle.status = message.status;
      for (const listener of handle.statusListeners) listener(message.status);
      updateOverall();
    }
  }

  /** What the database's opener says for `arg`. */
  function optionsFor(database: string, arg: unknown[]): OpenOptions {
    if (!databases[database]) throw new Error(`no database is named "${database}"`);
    const opener = options.open[database];
    if (!opener) throw new Error(`createClient's \`open\` doesn't say how "${database}" is opened`);
    return opener(...arg);
  }

  function updateOverall() {
    const all = [...handles.values()].map((handle) => handle.status);
    const next: OverallStatus = all.includes("offline") ? "offline" : all.includes("syncing") ? "syncing" : "synced";
    if (next === overall) return;
    overall = next;
    for (const listener of statusListeners) listener(next);
  }

  return {
    get status() {
      return overall;
    },
    onStatus(listener) {
      statusListeners.add(listener);
      return () => statusListeners.delete(listener);
    },
    onChange(listener) {
      changeListeners.add(listener);
      return () => changeListeners.delete(listener);
    },

    async close() {
      await Promise.all([...handles.values()].map((handle) => handle.shut()));
      worker?.terminate?.();
      worker = undefined;
    },

    file: (database, ...arg) => optionsFor(database, arg).file,

    async remove(database, ...arg) {
      const { file } = optionsFor(database, arg);
      await shared.get(`${database}\n${file}`)?.shut();
      await request({ type: "remove", file });
    },

    open(database, ...arg) {
      const kind = databases[database];
      const openOptions = optionsFor(database, arg);
      const sharedAs = `${database}\n${openOptions.file}`;
      const open = shared.get(sharedAs);
      if (open) {
        open.opens++;
        return open.db;
      }
      const methods = methodNames(kind);
      const handle = ++nextId;
      const state: HandleState = { status: openOptions.sync ? "syncing" : undefined, changeListeners: new Set(), statusListeners: new Set(), shut: () => shut(false) };
      handles.set(handle, state);
      updateOverall();
      // Posted before any call on it, so every call reaches the worker after its database is opened.
      post({ type: "open", handle, database, device, ...openOptions });
      let shutting: Promise<void> | undefined;
      const shut = (destroy: boolean) => {
        if (shared.get(sharedAs)?.db === db) shared.delete(sharedAs);
        shutting ??= (async () => {
          await request({ type: "close", handle, destroy });
          handles.delete(handle);
          updateOverall();
        })();
        return shutting;
      };

      const controls: Controls = {
        get status() {
          return state.status;
        },
        onChange(listener) {
          state.changeListeners.add(listener);
          return () => state.changeListeners.delete(listener);
        },
        onStatus(listener) {
          state.statusListeners.add(listener);
          return () => state.statusListeners.delete(listener);
        },
        sync: () => request({ type: "sync", handle }),
        close: async () => {
          const open = shared.get(sharedAs);
          if (open?.db === db && --open.opens > 0) return;
          await shut(false);
        },
        destroy: () => shut(true),
      };
      const db: Record<string, unknown> = Object.defineProperties({}, Object.getOwnPropertyDescriptors(controls));
      for (const name of methods) db[name] = (...args: unknown[]) => request({ type: "call", handle, name, args });
      shared.set(sharedAs, { db: db as Handle<any>, opens: 1, shut: () => shut(false) });
      return db as Handle<Databases[typeof database]>;
    },
  };
}

/** `Omit<T, "id">`, for each kind of message on its own. */
type WithoutId<T> = T extends unknown ? Omit<T, "id"> : never;

type HandleState = {
  status: SyncStatus | undefined;
  changeListeners: Set<() => void>;
  statusListeners: Set<(status: SyncStatus) => void>;
  /** Closes it, however many opens it has. */
  shut: () => Promise<void>;
};

/** A random ID for this browser, kept in localStorage: it says nothing about who or where it is. */
function deviceId(): string {
  let device = localStorage.getItem("starlingdb-device");
  if (!device) {
    device = crypto.randomUUID();
    localStorage.setItem("starlingdb-device", device);
  }
  return device;
}
