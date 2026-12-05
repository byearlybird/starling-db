# @starlingdb/worker

[StarlingDB](../ts) in a web worker, without writing the worker.

A browser only gives out the synchronous file handles StarlingDB stores its files through in a
dedicated worker, so every app needs one, and code to call it from the page. This package is that
code:

- you write each kind of database once, as a class;
- the worker serves the classes;
- the page calls their methods, typed.

It can also sync each database with a server and keep it in step.

## Three files

```ts
// db.ts: imported by both the page and the worker
import { Database } from "@starlingdb/worker";

export class Tasks extends Database<{ tasks: { title: string; done: boolean } }> {
  add(title: string) {
    this.tx.insert("tasks", crypto.randomUUID(), { title, done: false });
  }
  toggle(id: string) {
    this.tx.update("tasks", id, { done: !this.tx.get("tasks", id)?.done });
  }
  all() {
    return this.tx.query("tasks");
  }
}

export const databases = { tasks: Tasks };
```

```ts
// db.worker.ts
import { serve } from "@starlingdb/worker/serve";
import { databases } from "./db";

serve(databases);
```

```ts
// client.ts: the page's side
import { createClient } from "@starlingdb/worker";
import { databases } from "./db";

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    tasks: () => ({ file: "tasks" }), // how each database is opened, said once
  },
});
const db = client.open("tasks");

await db.add("Buy milk"); // (title: string) => Promise<void>
const all = await db.all(); // Found<Task>[]
db.onChange(() => render()); // after a write here or in another tab, or a sync
```

`new Worker(new URL(..., import.meta.url))` is the form bundlers (Vite, webpack, Parcel) find a
worker by, so it stays in your code. Nothing starts until a database is opened, so the client can
be made as its module loads, and imported wherever it's used.

## Methods

- **The schema is the type argument:** `Database<{ tasks: Task }>`. `this.tx` is typed from it.
- **Each method is one transaction.**
  - What it writes commits together, or not at all if it throws.
  - No other tab's write comes between its reads and its writes.
  - One that only reads tells no one. One that wrote is synced, and other tabs hear of it.
- **Methods run in the worker.**
  - They can't use the page's variables, and they must not be async: the library refuses one that is.
  - What they take and return is copied across, so it must be plain data.
  - `this.tx` is the transaction of the call being run. It's `protected`, so the page can't reach it.
  - Each call gets a new instance of the class, so a field keeps nothing from one call to the next.
- **Write them as methods** (`add() {}`), not arrow-function fields (`add = () => {}`): the library
  finds them on the class.
- **A few names are the handle's own:** `status`, `onChange`, `onStatus`, `sync`, `close` and
  `destroy`. A class that uses one is refused when it's opened.
- **On the page,** each method returns a promise: `add(title: string)` is called as `await db.add("…")`.
  `Handle<typeof Tasks>` is the type of what `open` returns.

## Opening a database

`open` in `createClient` has an opener for each database: a function that gives its options.
Everything names a database by its opener's argument, if it takes one:

```ts
open: {
  tasks: () => ({ file: "tasks", sync: { url: "/api/sync" } }),
  project: (id: string) => ({ file: `project-${id}`, sync: { url: `/api/projects/${id}/sync` } }),
}

client.open("tasks");
client.open("project", id);
client.remove("project", id);
```

An opener takes one argument at most: several values go in an object. Its options:

| Option         |                                                                                                                                     |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `file`         | The file's name in this origin's OPFS, without an extension.                                                                        |
| `secret`       | 32 bytes. Seals every record before it syncs, as `sealed` does. It keeps a second file, `<file>.sealed`.                            |
| `sync.url`     | Each request of a sync is POSTed here; the server answers with `answerSync`.                                                        |
| `sync.live`    | A WebSocket on which the server says "changed". The library syncs when it opens and on every message, and reconnects when it drops. |
| `sync.headers` | Sent with every sync request, e.g. `Authorization`.                                                                                 |

On Cloudflare, `SyncedObject` from `@starlingdb/cloudflare` is the server's half of `sync`: it
answers `url`, and is the socket at `live`.

- **`client.open`** returns the database at once. Its calls wait until it's open. Opening a file
  that's open already gives the same handle, which closes when each `open` of it has closed.
- **An opener is synchronous.** A file name or key that takes work to find, such as one derived
  from a secret, is worked out before the client is made, as with a top-level `await`.
- **`client.remove`** deletes a database's files from this browser, sealed or not, and closes it
  first if it's open in this tab.
- **`client.file`** gives the name of the file a database is kept in.

`device` (an option of `createClient`) names this browser in the records it writes. By default it's a
random ID kept in `localStorage`.

## Status

- `db.status` is one of:
  - `syncing`
  - `synced`
  - `offline`: it couldn't reach the server, and will try again
  - `gone`: the server answered 410, or closed the socket with 4410. It no longer has the database, so syncing stops.
- `client.status` is the worst status across all your open databases, for one badge in the app.
- `db.sync()` syncs now. It resolves once the database is in step, and rejects if it can't be.

## What's left to the app

- When a database opens, closes or is deleted: `client.remove` deletes one, and `db.destroy()` one
  you have open.
- Calls to its own server that aren't syncs, such as invites.
- A read-then-write that spans two databases: read from one, and pass the result to a method of the other.

The four apps in [`apps/`](../../apps) use it, from one database to many, sealed and shared.

## Testing an app

`createClientInMemory` (from `@starlingdb/worker/memory`) is `createClient` without a worker: it runs
the worker's half in the same process, on databases in memory. It needs no worker and no OPFS, so it works in Bun, Node or a test runner's DOM:

```ts
import { createClientInMemory } from "@starlingdb/worker/memory";

const client = createClientInMemory(
  { tasks: Tasks },
  { open: { tasks: () => ({ file: "tasks" }) } },
);
const db = client.open("tasks");
await db.add("Buy milk");
```

## Tests

```bash
pnpm --filter @starlingdb/worker test
```

The tests run the page's and the worker's halves in one process, joined by a `MessageChannel`, on
databases in memory.
