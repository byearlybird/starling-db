# @starlingdb/react

React hooks for [@starlingdb/worker](../worker). They give you a client's databases, what the
databases hold, and how they sync.

## Setup

`createHooks` makes the hooks for a client. Every hook then knows the databases' methods and how each
database is opened. See @starlingdb/worker's README for the client, the database classes and the
worker file.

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

You don't need a provider, because the hooks hold the client. Render the app as it is.

## Hooks

```tsx
function Tasks() {
  const db = useDatabase("tasks");
  const tasks = useQuery(db, (db) => db.all()); // reloads after each change, local or synced
  const status = useSyncStatus(); // "syncing" | "synced" | "offline"
  if (!db || !tasks) return null;
  return <List tasks={tasks} onAdd={(title) => db.add(title)} />;
}
```

| Hook                            | Gives                                                                                                                                                                                                                                                   |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `useDatabase(name, arg?)`       | The database's handle, open while the component is mounted. `arg` is the opener's argument, with its type: `useDatabase("project", id)`. `undefined` until the database is open. Components that open the same file share one handle.                   |
| `useDatabases(name, items)`     | One handle for each item in a list: `useDatabases("project", ids)`. Each item is an opener's argument. When an item leaves the list, its database closes. An item that stays keeps its handle.                                                          |
| `useQuery(source, load, deps?)` | What `load(source)` resolves to, loaded again after each change. `source` is a handle, or the client to reload on a change to any database. `undefined` while `source` is `undefined`. If a load rejects, the error goes to the nearest error boundary. |
| `useSyncStatus()`               | The worst status across every open database, for a single badge.                                                                                                                                                                                        |
| `useSyncStatus(db)`             | That database's own status, including `gone`.                                                                                                                                                                                                           |

Outside a component's lifetime, such as in an event handler, use the client itself.
`client.open("project", id)` and `client.remove("project", id)` name a database the same way the
hooks do.

## Notes

- **Openers are called on each render,** so keep them quick and simple. Work out anything slow, such
  as a key derived with WebCrypto, before you create the client. A top-level `await` works for this.
- **Only the file name is compared** between renders. A database stays open as long as its opener
  returns the same file.
- **StrictMode** mounts every component twice in development. Closing waits a moment, so the second
  mount reuses what the first mount opened instead of opening it again.
- **`useQuery` ignores stale loads.** If a load resolves after a newer one started, its result is
  dropped.
- **Nothing closes the client.** It starts its worker when the first database is opened, and lives as
  long as the page.

## Testing

`createClientInMemory` from `@starlingdb/worker/memory` is a client with no worker, on databases in
memory. Pass it to `createHooks` in place of the real client:

```ts
const client = createClientInMemory(databases, { open: { tasks: () => ({ file: "tasks" }) } });
const { useDatabase, useQuery } = createHooks(client);
```

The four apps in [`apps/`](../../apps) use the hooks.

## Tests

```bash
pnpm --filter @starlingdb/react test
```

The tests render the hooks in StrictMode, in happy-dom, on databases in memory.
