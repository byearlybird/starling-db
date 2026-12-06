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
app. Call it in a dedicated worker.

```ts
import { open, openInMemory } from "@starlingdb/core";

type Todo = { title: string; done: boolean };

// "app.starling" is the file name. "laptop" is the device name of this copy.
const db = await open<{ todos: Todo }>("app.starling", "laptop");

const id = crypto.randomUUID();
await db.insert("todos", id, { title: "Buy milk", done: false });
await db.update("todos", id, { done: true }); // changes only `done`
const notDone = await db.query("todos", { where: { done: false } });

// Any two copies sync. Here the second copy is in memory. In your app, it is on another device or
// a server, and each request and answer travels between them as JSON.
const phone = await openInMemory<{ todos: Todo }>("phone");
await phone.sync((request) => db.answerSync(request));
console.log((await phone.root()) === (await db.root())); // true: both hold the same records
```

## On a server

`@starlingdb/core/node` keeps a copy in a file on disk, under Node or Bun. Its `Db` is synchronous.

```ts
import { Db, answerSync, diskFile } from "@starlingdb/core/node";

const db = new Db(diskFile("/data/user.starling"), "server");
const reply = answerSync(db, request); // for each request a device's `db.sync` sends
```

`openInMemory` and `sealed` from the main entry also work under Node 20.16 or later, and under Bun.

## What is in the package

| Import                     | What it holds                                                                              |
| -------------------------- | ------------------------------------------------------------------------------------------ |
| `@starlingdb/core`         | `open`, `openInMemory`, `answerSync`, `memoryFile`, and `sealed` for end-to-end encryption |
| `@starlingdb/core/node`    | `Db`, `diskFile`, `answerSync` and `memoryFile`, for Node and Bun                          |
| `@starlingdb/core/http`    | `handleSync` and `httpExchange`: a sync over HTTP, for any runtime with `Request`          |
| `@starlingdb/core/testing` | `checkFile`, which tests a file type of your own against a model                           |
| `@starlingdb/core/wasm`    | The synchronous `Db` class underneath, for a runtime that sets up the WebAssembly itself   |

## Read more

- [Quickstart](https://starlingdb.dev/typescript/quickstart/)
- [Records and queries](https://starlingdb.dev/typescript/records/)
- [How merging works](https://starlingdb.dev/merging/)
- [Syncing through a server](https://starlingdb.dev/guides/server/)
- [End-to-end encryption](https://starlingdb.dev/guides/encryption/)
- [The source, and what is not here yet](https://github.com/byearlybird/starlingdb#readme)

For Cloudflare Durable Objects, see `@starlingdb/cloudflare`. For a shell, see `@starlingdb/cli`.

## License

MPL-2.0
