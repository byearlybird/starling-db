# @starlingdb/cloudflare

This package runs StarlingDB in Cloudflare Durable Objects. A Durable Object is a Cloudflare Worker
instance with its own storage.

- `SyncedObject` is the object that devices sync with, over the protocol in `@starlingdb/core/http`.
- `durableFile` keeps a database's file in an object's SQLite storage, for an object you write
  yourself.

## Use it

```bash
npm install @starlingdb/cloudflare @starlingdb/core
```

Extend `SyncedObject`, and send each device's requests to its object. The object answers both a
sync (a POST) and the socket on which a device hears of changes.

```ts
import { SyncedObject } from "@starlingdb/cloudflare";

export class Tasks extends SyncedObject<Env> {
  // Your server's own work reads and writes `this.db`. Call `changed` after a write.
  addTask(id: string, title: string) {
    this.db.insert("tasks", id, { title, done: false });
    this.changed();
  }
}

export default {
  async fetch(request: Request, env: Env) {
    const user = await signedInUser(request); // Yours. Check it before any request reaches an object.
    if (!user) return new Response("sign in", { status: 401 });
    return env.TASKS.get(env.TASKS.idFromName(user.id)).fetch(request);
  },
};
```

The object must be SQLite-backed: name its class under `new_sqlite_classes` in the migration in
your `wrangler.jsonc`.

| Call              | What it does                                                              |
| ----------------- | ------------------------------------------------------------------------- |
| `this.db`         | The server's copy, a `Db`. Every call on it is synchronous.               |
| `fetch(request)`  | Answers a device's sync or opens its socket.                              |
| `sync(request)`   | Answers one sync request, for a server that carries requests itself.      |
| `changed()`       | Tells every open socket to sync. Call it after your own writes.           |
| `accept(...tags)` | Accepts a socket with tags, when you override `fetch`.                    |
| `destroy()`       | Deletes everything held, for good. Devices then see the database as gone. |
| `destroyed`       | Whether `destroy` was called.                                             |

`fetch` answers 410 once the object is destroyed, and 400 with the reason for a request that is not
a sync request it can read.

### Names it keeps for itself

`SyncedObject` and `durableFile` store the database in the object's own storage, under these names.
Do not use them for anything else.

- The SQL tables `starling_file` and `starling_pages`.
- The storage key `starling_destroyed`.

The [main README](https://github.com/byearlybird/starlingdb#syncing-through-a-server) says how the
sync works and shows a client.

## Work on it

```bash
pnpm --filter @starlingdb/core build
pnpm --filter @starlingdb/cloudflare build
pnpm --filter @starlingdb/cloudflare test   # bundles tests/worker.js with wrangler, and runs it in Miniflare
```
