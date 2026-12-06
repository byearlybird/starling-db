# @starlingdb/worker

This package runs [StarlingDB](../ts) in a web worker, so you don't have to write the worker
yourself.

StarlingDB stores its files through synchronous file handles. Browsers give out those handles only
in a dedicated worker. So every app needs a worker, plus code to call it from the page. This package
is that code:

- You write each kind of database once, as a class.
- The worker serves the classes.
- The page calls their methods, with types.

It can also sync each database with a server and keep the two in step.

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
    tasks: () => ({ file: "tasks" }), // how each database is opened, stated once
  },
});
const db = client.open("tasks");

await db.add("Buy milk"); // (title: string) => Promise<void>
const all = await db.all(); // Found<Task>[]
db.onChange(() => render()); // after a write here or in another tab, or a sync
```

Bundlers (Vite, webpack, Parcel) find a worker by the form
`new Worker(new URL(..., import.meta.url))`, so that line stays in your code. Nothing starts until
you open a database. So you can create the client when its module loads, and import it wherever you
use it.

## Methods

- **The schema is the type argument:** `Database<{ tasks: Task }>`. `this.tx` gets its types from
  it.
- **Each method is one transaction.**
  - Everything it writes commits together. If it throws, nothing commits.
  - No other tab's write comes between its reads and its writes.
  - A method that only reads notifies no one. A method that wrote is synced, and other tabs are told.
- **Methods run in the worker.**
  - They can't use the page's variables.
  - They must not be async. The library refuses an async method.
  - Their arguments and return values are copied between page and worker, so they must be plain
    data.
  - `this.tx` is the transaction of the current call. It's `protected`, so the page can't reach it.
  - Each call gets a new instance of the class, so a field keeps nothing from one call to the next.
- **Write them as methods** (`add() {}`), not arrow-function fields (`add = () => {}`). The library
  finds them on the class.
- **Some names are reserved for the handle:** `status`, `onChange`, `onStatus`, `sync`, `close` and
  `destroy`. If a class uses one, opening it fails.
- **On the page,** each method returns a promise. You call `add(title: string)` as
  `await db.add("…")`. `Handle<typeof Tasks>` is the type of what `open` returns.

## Opening a database

The `open` option of `createClient` has an opener for each database. An opener is a function that
returns the database's options. If the opener takes an argument, you name the database by the
opener's name plus that argument everywhere:

```ts
open: {
  tasks: () => ({ file: "tasks", sync: { url: "/api/sync" } }),
  project: (id: string) => ({ file: `project-${id}`, sync: { url: `/api/projects/${id}/sync` } }),
}

client.open("tasks");
client.open("project", id);
client.remove("project", id);
```

An opener takes at most one argument. To pass several values, put them in an object. The options
are:

| Option         |                                                                                                                                             |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `file`         | The file's name in this origin's OPFS, without an extension.                                                                                |
| `secret`       | 32 bytes. Seals (encrypts) every record before it syncs, as `sealed` does. Keeps a second file, `<file>.sealed`.                            |
| `sync.url`     | Each request of a sync is POSTed here. The server answers with `answerSync`.                                                                |
| `sync.live`    | A WebSocket on which the server says "changed". The library syncs when the socket opens and on every message, and reconnects when it drops. |
| `sync.headers` | Sent with every sync request, for example `Authorization`.                                                                                  |

On Cloudflare, `SyncedObject` from `@starlingdb/cloudflare` is the server's half of `sync`. It
answers at `url`, and it is the socket at `live`.

- **`client.open`** returns the database at once. Its calls wait until it's open. If the file is
  already open, you get the same handle. It closes once every `open` of it has closed.
- **An opener is synchronous.** Some file names or keys take work to find, such as one derived from
  a secret. Work those out before you create the client, for example with a top-level `await`.
- **`client.remove`** deletes a database's files from this browser, sealed or not. If the database
  is open in this tab, it closes it first.
- **`client.file`** gives the name of the file that holds a database.

`device` (an option of `createClient`) names this browser in the records it writes. By default it's
a random ID kept in `localStorage`.

## Status

- `db.status` is one of:
  - `syncing`
  - `synced`
  - `offline`: it couldn't reach the server, and will try again
  - `gone`: the server answered 410, or closed the socket with 4410. The server no longer has the
    database, so syncing stops.
- `client.status` is the worst status across all your open databases, for a single badge in the
  app.
- `db.sync()` syncs now. It resolves once the database is in step, and rejects if it can't get there.

## What your app must handle

- When a database opens, closes or is deleted. `client.remove` deletes any database, and
  `db.destroy()` deletes one you have open.
- Calls to its own server that aren't syncs, such as invites.
- A read-then-write that spans two databases. Read from one, and pass the result to a method of the
  other.

The four apps in [`apps/`](../../apps) use this package. They range from one database to many,
sealed and shared.

## Testing an app

`createClientInMemory` (from `@starlingdb/worker/memory`) is `createClient` without a worker. It runs
the worker's half in the same process, on databases in memory. It needs no worker and no OPFS, so it
works in Bun, Node or a test runner's DOM:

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

The tests run the page's half and the worker's half in one process, joined by a `MessageChannel`,
on databases in memory.
