# @starlingdb/core

StarlingDB is an embedded database for apps and agents. You keep a copy for every user, device and
agent. You write to each copy on its own, then merge the copies in any order.

This package is the database itself, for browsers, Node, Bun and Cloudflare. It is a Rust crate
built to WebAssembly, with TypeScript types.

StarlingDB is in alpha. Its file format and its API can still change, and there is no tool to
convert files between versions.

```bash
npm install @starlingdb/core
```

## In a browser

`open` keeps the database in a file in the origin private file system, shared by every tab of your
app. Call it in a dedicated worker. With Vite, set `worker: { format: "es" }` in `vite.config.ts`,
so that the worker can use `await` at the top of its file.

A record holds JSON. A `Date`, `Map`, `Set`, `NaN` or function in a record is refused, by the types
and at run time, because it would read back as something else.

```ts
import { memory, open, sync } from "@starlingdb/core";

type Todo = { title: string; done: boolean };

// "app.starling" is the file name. `device` names this copy of the data in its writes.
// Make a name once for each device, store it, and pass it on every open.
const shared = await open<{ todos: Todo }>("app.starling", { device: "laptop" });

// `use` waits until this tab has the file, then gives you `db`. Its calls return results directly,
// so the function must not be async.
const id = crypto.randomUUID();
const notDone = await shared.use((db) => {
  db.insert("todos", id, { title: "Buy milk", done: false });
  db.update("todos", id, { done: true }); // changes only `done`
  return db.query("todos", { where: { done: false } });
});

// Any two copies sync. Here the second copy is in memory. In your app, it is on another device or
// a server, and each request and answer travels between them as JSON.
const phone = await open<{ todos: Todo }>("phone", { device: "phone", adapter: memory() });
const { same } = await sync(phone, (request) => shared.use((db) => db.answerSync(request)));
console.log(same); // true: both hold the same records
```

## On a server

`@starlingdb/core/node` keeps a copy in a file on disk, under Node or Bun. Its `Db` is what `use`
gives you in a browser. A server has its file to itself, so it needs no `use`.

```ts
import { Db, diskFile } from "@starlingdb/core/node";

const db = new Db(diskFile("/data/user.starling"), "server");
const reply = db.answerSync(request); // for each request a device's `sync` sends
```

This `Db` can start a sync too: pass it to `sync` from `@starlingdb/core`.

With `adapter: memory()`, `open` from the main entry also works under Node 20.16 or later, and under
Bun.

## Errors

Every error that StarlingDB throws has a `code`. Check the code, not the message. An error that
your own code throws, such as in a transaction, reaches you as you threw it.

```ts
import type { DbError } from "@starlingdb/core";

try {
  await shared.use((db) => db.insert("todos", id, todo));
} catch (error) {
  if ((error as DbError).code !== "exists") throw error;
}
```

The codes are `"invalid"`, `"exists"`, `"not-found"`, `"deleted"`, `"version"`, `"damaged"`,
`"busy"`, `"unusable"`, `"io"`, `"closed"`, `"network"`, `"http"` and `"gone"`.

## What is in the package

| Import                     | What it holds                                                                     |
| -------------------------- | --------------------------------------------------------------------------------- |
| `@starlingdb/core`         | `open`, `memoryFile`, and where `open` keeps files: `opfs` and `memory`           |
| `@starlingdb/core/node`    | `Db`, `diskFile` and `memoryFile`, for Node and Bun                               |
| `@starlingdb/core/http`    | `handleSync` and `httpExchange`: a sync over HTTP, for any runtime with `Request` |
| `@starlingdb/core/testing` | `checkFile`, which tests a file type of your own against a model                  |

Two more exports are internal: `@starlingdb/core/wasm` and `@starlingdb/core/starlingdb_bg.wasm`.
The entries above set them up for you. `@starlingdb/cloudflare` uses them to run in a Worker. Import
them yourself only for a runtime that no entry covers, and expect them to change.

## Read more

- [Quickstart](https://starlingdb.dev/typescript/quickstart/)
- [Read and write records](https://starlingdb.dev/typescript/records/)
- [How merging works](https://starlingdb.dev/merging/)
- [Syncing through a server](https://starlingdb.dev/guides/server/)
- [The source, and what is not here yet](https://github.com/byearlybird/starlingdb#readme)

For Cloudflare Durable Objects, see `@starlingdb/cloudflare`.

## License

MPL-2.0
