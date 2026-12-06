# Query and mutation hooks

2026-12-05 · Accepted

## Problem

Reading one value takes two hooks, and both can be `undefined`:

```tsx
const db = useDatabase("tasks");
const tasks = useQuery(db, (db) => db.tasks(done), [done]);
if (!db || !tasks) return null;
```

`deps` is easy to get wrong. Reading many databases takes `useDatabases`, a client-wide query and a `ready` flag.

## Decision

### Databases declare their queries and mutators

```ts
export const Project = defineDatabase<{ info: { name: string }; tasks: Task }>()({
  queries: {
    name: (tx) => tx.get("info", "project")?.name ?? "…",
    tasks: (tx, done?: boolean) =>
      tx
        .query("tasks", { orderBy: { field: "createdAt" } })
        .filter((task) => done === undefined || task.values.done === done),
  },
  mutators: {
    rename: (tx, name: string) => tx.update("info", "project", { name }),
    add: (tx, title: string) =>
      tx.insert("tasks", crypto.randomUUID(), { title, done: false, createdAt: Date.now() }),
  },
});
```

A handle gets `db.query.tasks()` and `db.mutate.add(title)`. The library no longer finds methods on a class's prototype, and no names are reserved. Queries get a `tx` that can't write, so a query that writes doesn't compile.

### The hooks name a database

A database with no opener argument is its name. One with an argument is `[name, arg]`, as `client.open` takes. Passing `null` to `useQuery` opens nothing.

```tsx
const { data: name } = useQuery("home", "name");
const { status, data, error } = useQuery(["project", id], "tasks", done);
const { data: tasks } = useSuspenseQuery(["project", id], "tasks", done);
const names = useQueries("project", ids, "name"); // results, in the order of ids
const project = useDatabase(["project", id]);

project.mutate.add(title);
project.sync();

useQuery(id ? ["project", id] : null, "tasks");
```

`useQuery` returns `status`, `data` and `error`, as TanStack Query and SWR do. `data` is set only when `status` is `"success"`. `useSuspenseQuery` suspends until loaded and throws a failed load to the error boundary, so its `data` is always set. `useSuspenseQueries` is its list form.

`useDatabase` returns the handle at once, never `undefined`. Calls wait for the database to open. It is for what doesn't reload: mutators, `sync()`, and one-off reads. A mutator returns a promise, so callers catch its errors.

Nothing needs invalidating: a mutation fires the database's change event, and every query on it reloads. A database closes a second after its last hook unmounts.

## How the hooks behave

- A query reloads when its key changes: the database's file name, the query name, and its arguments serialized with sorted keys. Arguments must be plain data. Anything else throws.
- A result is returned only while its key is current.
- A reload reuses each unchanged part of the old result, so memoized rows don't re-render.
- Results live in a store outside components, which Suspense needs. Components asking for the same query share one load. A result is kept for `keepMs` after its last use.

## Later, when measured

- **One reload per frame**, for bursts of writes.
- **Reloading only what changed.** Queries record the collections they read, mutators record the collections they write, and the change event names them.

## Rejected

- **Closures with `deps`** hide what a query depends on.
- **Putting the opener argument in the argument list**, as in `useQuery("project", id, "tasks")`. Then the query name's position varies by database.
- **An options object and `combine` for `useQueries`.** It is a second calling style.
- **`useMutation` per mutator, with a status.** Five mutators need five hooks, and local writes need no pending state.
- **TanStack Query itself.** The change events already do its invalidating. It adds a dependency.
- **Automerge's model.** It suits small in-memory documents, not files in a worker.

## Caveats

- `onClick={project.mutate.clear}` passes the click event to a mutator that takes no arguments. The event can't be copied to the worker, so the call fails.
- A mutator called after unmount can hit a closed handle. Writes that outlive a component use `client.open`.
- A query reads one database. Combine databases in the component.
