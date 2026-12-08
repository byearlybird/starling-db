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
import { open, openInMemory } from "@starlingdb/core";

type Todo = { title: string; done: boolean };

// "app.starling" is the file name. `device` names this copy of the data in its writes.
// Make a name once for each device, store it, and pass it on every open.
const db = await open<{ todos: Todo }>("app.starling", { device: "laptop" });

const id = crypto.randomUUID();
await db.insert("todos", id, { title: "Buy milk", done: false });
await db.update("todos", id, { done: true }); // changes only `done`
const notDone = await db.query("todos", { where: { done: false } });

// Any two copies sync. Here the second copy is in memory. In your app, it is on another device or
// a server, and each request and answer travels between them as JSON.
const phone = await openInMemory<{ todos: Todo }>({ device: "phone" });
await phone.sync((request) => db.answerSync(request));
console.log((await phone.root()) === (await db.root())); // true: both hold the same records
```

## On a server

`@starlingdb/core/node` keeps a copy in a file on disk, under Node or Bun. Its `Db` is synchronous.

```ts
import { Db, diskFile } from "@starlingdb/core/node";

const db = new Db(diskFile("/data/user.starling"), "server");
const reply = db.answerSync(request); // for each request a device's `db.sync` sends
```

`openInMemory` from the main entry also works under Node 20.16 or later, and under Bun.

## Errors

Every error that StarlingDB throws has a `code`. Check the code, not the message. An error that
your own code throws, such as in a transaction, reaches you as you threw it.

```ts
import type { DbError } from "@starlingdb/core";

try {
  await db.insert("todos", id, todo);
} catch (error) {
  if ((error as DbError).code !== "exists") throw error;
}
```

The codes are `"invalid"`, `"exists"`, `"not-found"`, `"deleted"`, `"version"`, `"damaged"`,
`"busy"`, `"unusable"`, `"io"`, `"closed"`, `"secret"`, `"network"`, `"http"` and `"gone"`. The
[API reference](https://starlingdb.dev/reference/) says what each means.

## What is in the package

| Import                     | What it holds                                                                                 |
| -------------------------- | --------------------------------------------------------------------------------------------- |
| `@starlingdb/core`         | `open` and `openInMemory`, with a `secret` option for end-to-end encryption, and `memoryFile` |
| `@starlingdb/core/node`    | `Db`, `diskFile` and `memoryFile`, for Node and Bun                                           |
| `@starlingdb/core/http`    | `handleSync` and `httpExchange`: a sync over HTTP, for any runtime with `Request`             |
| `@starlingdb/core/testing` | `checkFile`, which tests a file type of your own against a model                              |

Two more exports are internal: `@starlingdb/core/wasm` and `@starlingdb/core/starlingdb_bg.wasm`.
The entries above set them up for you. `@starlingdb/cloudflare` uses them to run in a Worker. Import
them yourself only for a runtime that no entry covers, and expect them to change.

## Read more

- [Quickstart](https://starlingdb.dev/typescript/quickstart/)
- [Records and queries](https://starlingdb.dev/typescript/records/)
- [How merging works](https://starlingdb.dev/merging/)
- [Syncing through a server](https://starlingdb.dev/guides/server/)
- [End-to-end encryption](https://starlingdb.dev/guides/encryption/)
- [API reference](https://starlingdb.dev/reference/)
- [The source, and what is not here yet](https://github.com/byearlybird/starlingdb#readme)

For Cloudflare Durable Objects, see `@starlingdb/cloudflare`. For a shell, see `@starlingdb/cli`.

## License

MPL-2.0
