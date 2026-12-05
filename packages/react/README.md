# @starlingdb/react

React hooks for [@starlingdb/worker](../worker): for a client's databases, what they hold, and how
they sync.

## Setup

`createHooks` makes the hooks for a client (see @starlingdb/worker's README for the client, the
database classes and the worker file), so every hook knows the databases' methods and how each is
opened:

```ts
// client.ts
import { createHooks } from "@starlingdb/react";
import { createClient } from "@starlingdb/worker";
import { databases } from "./db";

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    tasks: () => ({ file: "tasks", sync: { url: "/api/sync" } }),
    project: (id: string) => ({ file: `project-${id}`, sync: { url: `/api/projects/${id}/sync` } }),
  },
});

export const { useDatabase, useDatabases, useQuery, useSyncStatus } = createHooks(client);
```

There is no provider: the hooks hold the client. Render the app as it is.

## Hooks

```tsx
function Tasks() {
  const db = useDatabase("tasks");
  const tasks = useQuery(db, (db) => db.all()); // again after each change, here or synced
  const status = useSyncStatus(); // "syncing" | "synced" | "offline"
  if (!db || !tasks) return null;
  return <List tasks={tasks} onAdd={(title) => db.add(title)} />;
}
```

| Hook                            | Gives                                                                                                                                                                                                                          |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `useDatabase(name, arg?)`       | The database's handle, open while the component is. `arg` is its opener's, typed from it: `useDatabase("project", id)`. `undefined` until it's open. Components that open the same file share one handle.                      |
| `useDatabases(name, items)`     | One handle for each of a list: `useDatabases("project", ids)`. An item is the opener's argument. One that leaves the list is closed; one that stays keeps its handle.                                                          |
| `useQuery(source, load, deps?)` | What `load(source)` resolves to, loaded again after each change. `source` is a handle, or the client for a change to any database. `undefined` while `source` is. A load that rejects is thrown to the nearest error boundary. |
| `useSyncStatus()`               | The worst status across every open database, for one badge.                                                                                                                                                                    |
| `useSyncStatus(db)`             | That database's own status, `gone` included.                                                                                                                                                                                   |

Outside a component's life, as in an event handler, use the client itself: `client.open("project", id)`
and `client.remove("project", id)` name a database as the hooks do.

## Notes

- **Openers are called on each render,** so they should be quick and plain: work out anything
  slow, such as a key derived with WebCrypto, before the client is made, as with a top-level
  `await`.
- **Only the file is compared** between renders: a database stays open while its opener gives the
  same file.
- **StrictMode** mounts every component twice in development. Closes wait a moment, so the second
  mount reuses what the first opened instead of opening it again.
- **`useQuery` drops a stale load:** one that resolves after a newer one started is ignored.
- **Nothing closes the client.** It starts its worker when the first database is opened, and lives
  as long as the page.

## Testing

`createClientInMemory` from `@starlingdb/worker/memory` is a client with no worker, on databases in
memory. Give `createHooks` one in place of the real client:

```ts
const client = createClientInMemory(databases, { open: { tasks: () => ({ file: "tasks" }) } });
const { useDatabase, useQuery } = createHooks(client);
```

The four apps in [`apps/`](../../apps) use the hooks.

## Tests

```bash
pnpm --filter @starlingdb/react test
```

They render the hooks in StrictMode, in happy-dom, on databases in memory.
