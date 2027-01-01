# @byearlybird/starling-db

StarlingDB is an embedded database for apps and agents. You keep a copy for every user, device and
agent. You write to each copy on its own, then merge the copies in any order.

This package is the database itself, for browsers, Node and Bun. It is a Rust crate
built to WebAssembly, with TypeScript types.

StarlingDB is in alpha. Its file format and its API can still change, and there is no tool to
convert files between versions.

```bash
npm install @byearlybird/starling-db
```

## In a browser

`open` from `@byearlybird/starling-db/web` keeps the database in a file in the origin private file system. Call
it in a dedicated worker. With Vite, set `worker: { format: "es" }` in `vite.config.ts`, so that the worker
can use `await` at the top of its file.

A record holds JSON. A `Date`, `Map`, `Set`, `NaN` or function in a record is refused, by the types
and at run time, because it would read back as something else.

```ts
import { openMemory, sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/web";

type Todo = { title: string; done: boolean };

const db = await open<{ todos: Todo }>("app.starling");

const id = crypto.randomUUID();
db.insert("todos", id, { title: "Buy milk", done: false });
db.update("todos", id, { done: true }); // changes only `done`
const notDone = db.query("todos", { where: { done: false } });

// Any two copies sync. Here the second copy is in memory. In your app, it is on another device or
// a server, and each request and answer travels between them as JSON.
const phone = await openMemory<{ todos: Todo }>();
const { same } = await sync(phone, (request) => db.answerSync(request));
console.log(same); // true: both hold the same records
```

One tab at a time can have the file. In a second tab, `open` rejects with `"busy"` after a second. The client
of [Starling](https://github.com/byearlybird/starling) shares one database between tabs.

A query can test the fields of an object with a nested `where`, and find an object in an array with
`contains`:

```ts
type Todo = {
  title: string;
  place: { city: string };
  steps: { title: string; done: boolean }[];
};

db.query("todos", {
  where: {
    place: { where: { city: "Oslo" } },
    steps: { contains: { title: { startsWith: "Call" }, done: false } }, // one step that is both
  },
});
```

## On a server

`open` from `@byearlybird/starling-db/node` keeps the database in a file on disk, under Node or Bun. It needs no
`await`. The `db` it gives has the same calls.

```ts
import { open } from "@byearlybird/starling-db/node";

const db = open("/data/user.starling");
const reply = db.answerSync(request); // for each request a device's `sync` sends
```

This `db` can start a sync too: pass it to `sync`.

A file is open in one place at a time, and a second `open` throws `"busy"`. So open each file once, and keep its
`db`. The path is used as it is. If part of it comes from outside, such as a user's ID, make sure that it cannot
lead to another directory.

`openFile`, from the same entry, opens a database in a file of your own: any object with `SyncFile`'s five
methods, such as one that keeps its bytes in another store. Nothing locks such a file, so make sure that only one
`db` has it.

Outside a browser, the package needs Node 20.16 or later, or Bun.

## Errors

Every error that StarlingDB throws has a `code`. Check the code, not the message. An error that
your own code throws, such as in a transaction, reaches you as you threw it.

```ts
import type { DbError } from "@byearlybird/starling-db";

try {
  db.insert("todos", id, todo);
} catch (error) {
  if ((error as DbError).code !== "exists") throw error;
}
```

The codes are `"invalid"`, `"exists"`, `"not-found"`, `"deleted"`, `"version"`, `"damaged"`,
`"busy"`, `"unusable"`, `"io"`, and `"closed"`.

## What is in the package

| Import                             | What it holds                                                                          |
| ---------------------------------- | -------------------------------------------------------------------------------------- |
| `@byearlybird/starling-db/web`     | `open`, for a file in a browser, with `list` and `remove`                              |
| `@byearlybird/starling-db/node`    | `open`, for a file on disk, and `openFile`, for a file of your own, under Node and Bun |
| `@byearlybird/starling-db`         | `openMemory`, for a database in memory, `sync`, and `memoryFile`                       |
| `@byearlybird/starling-db/testing` | `checkFile`, which tests a file type of your own against a model                       |

Two more exports are internal: `@byearlybird/starling-db/wasm` and `@byearlybird/starling-db/starling-db_bg.wasm`.
The entries above set them up for you. Import them yourself only for a runtime that no entry covers, and expect them to change.

## Read more

- [Quickstart](https://starlingdb.dev/typescript/quickstart/)
- [Read and write records](https://starlingdb.dev/typescript/records/)
- [How merging works](https://starlingdb.dev/merging/)
- [Syncing through a server](https://starlingdb.dev/guides/server/)
- [The source, and what is not here yet](https://github.com/byearlybird/starling-db#readme)

For a web app, [Starling](https://github.com/byearlybird/starling) is a ready-made server, and its client
adds a worker, React hooks, sign-in and encryption.

## License

Apache-2.0
