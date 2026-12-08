# StarlingDB

StarlingDB is an embedded database for apps and agents. You keep a copy for every user, device and
agent. You write to each copy on its own, then merge the copies in any order.

Each copy is one file. Your program reads and writes it in-process, with one writer at a time. Every
copy has a root hash: a hash of all its records. Two copies that hold the same records have the
same root hash. When you compare two copies, StarlingDB reads only the parts that differ.

StarlingDB is in alpha, so the file format and the API can still change. The documentation site in
`apps/docs` explains how to use it and compares it with SQLite.

| Folder                | What it is                                                                                                                                 |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `packages/core`       | The engine, a Rust crate. It is built to WebAssembly for `@starlingdb/core` and is not published itself.                                   |
| `packages/cli`        | `@starlingdb/cli`: `starlingdb`, a command line tool for Node and Bun that reads, writes, diffs and merges database files. It prints JSON. |
| `packages/ts`         | `@starlingdb/core`, the npm package: the crate built for browsers, Node, Bun and Cloudflare                                                |
| `packages/cloudflare` | `@starlingdb/cloudflare`: a database file kept in a Durable Object's storage, and `SyncedObject`, the sync server                          |
| `packages/editor`     | `@starlingdb/editor`, an in-page editor for a database's records                                                                           |
| `apps/docs`           | The documentation site, for TypeScript. Its pages show code from `apps/docs/snippets`, which `pnpm --filter docs check` compiles.          |

```bash
cargo test --release --workspace
SIM_SEEDS=5000 cargo test --release --test simulation        # the simulation, over more seeds than the default 100
cargo run --release --example bench_store 10000 "$(mktemp -d)"   # timings of the underlying store, as JSON
cargo run --release --example bench_queries 10000            # the same queries on StarlingDB and on SQLite
cargo run --release --example bench_crud 10000 "$(mktemp -d)"    # timings of everyday reads, writes and merges
```

`packages/core/tests/simulation.rs` is a deterministic simulation. It runs three copies of a
database on disks held in memory. One seeded random number generator decides every event:

- each write, merge, sync request and answer
- late or repeated delivery
- disk failures
- what a crash loses

After every step, the simulation checks each copy against a model. Each copy must recover from every
crash with a state it acknowledged, and all copies must converge. Last, the simulation damages bytes
of each file. The file must then either refuse to be read or read back what it held. If a seed
fails, the test prints it. To replay that run exactly, set `SIM_SEED=<seed>`.

## From a shell

You can use `starlingdb` to work on a database file from a shell. It is built for people and for
coding agents. Every command prints JSON. A command opens the file only while it runs, so several
programs can take turns on one file.

```bash
npm install -g @starlingdb/cli           # installs `starlingdb`. Or run it once with `npx @starlingdb/cli` or `bunx @starlingdb/cli`
starlingdb help                          # every command, the query and write JSON, and the output's shape

starlingdb write todos.starling '{ "op": "insert", "collection": "todos", "id": "t1", "values": { "title": "Buy milk", "done": false } }'
starlingdb describe todos.starling       # collections, their fields, sample records and the root
starlingdb query todos.starling todos '{ "where": { "done": false } }'

cp todos.starling mine.starling                  # a copy to work on
starlingdb write mine.starling '{ "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } }'
starlingdb diff todos.starling mine.starling     # what the two now hold differently, field by field
starlingdb merge todos.starling mine.starling --dry-run
starlingdb merge todos.starling mine.starling
rm mine.starling
```

Other commands:

- `diff` compares any two files.
- `verify` checks a file for damage.
- `dump` prints every record with its stamps, one per line.

A stamp records which write set a field and on which device. Each `write` stamps its fields with a
new device name used only for that run. So if you copy a file by any means, the copy still merges
with the original.

A merge never stops to ask you anything. Instead, `merge --base=<file>` lists the edits it drops in
`conflicts`. The base is a copy of the file as it was when the two files last agreed. An edit is
dropped when both files set the same field since then, or when one file deleted a record that the
other edited. `packages/cli/tests/cli.test.ts` tests the built tool: two copies edit the same
records, and merging them in either order gives the same root.

### With git

You can keep a database file in a git repository. Git cannot merge the file as text, but it can
hand the merge to `starlingdb`. `starlingdb` keeps both sides' edits and prints the conflicts it
settled. Git can also show each commit's changes as records, instead of "binary files differ":

```bash
# .gitattributes, committed
*.starling merge=starling diff=starling

# once in each clone: git keeps drivers in each clone's own config
git config merge.starling.driver 'starlingdb merge %A %B --base=%O >&2'
git config diff.starling.textconv 'starlingdb dump'
```

Git passes the common ancestor as `%O`, so `conflicts` compares with where both branches started.

A clone without the driver sees a conflict in a binary file instead. So does GitHub's merge button,
which runs no drivers. In that case, merge on your own machine. Or merge by hand from the three
versions git keeps while it waits:

- `git show :1:<file>`: the ancestor
- `:2:`: ours
- `:3:`: theirs

Git keeps a full copy of a binary file for each commit that changes it. So a large database that
changes often makes the repository grow.

## In a browser

The same crate builds to WebAssembly. In the browser, the database file lives in the origin private
file system (OPFS). `packages/ts` is the npm package of that build:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --root target/tools --locked   # the version in Cargo.lock
pnpm install
pnpm --filter @starlingdb/core build      # compiles the crate into packages/ts/dist
pnpm --filter @starlingdb/core test       # what the TypeScript types accept and refuse, then the sync and server tests
pnpm --filter docs dev               # the documentation site, which needs the package built
pnpm exec vp check                    # formatting, lint and types, across the repository
```

The entry point is `open(name, { device })` in `packages/ts/src/index.ts`. It returns a database that
every tab of an app shares, and each of its calls returns a promise. The tabs pass the file between
them. They must, because only one synchronous file handle can be open on a file at a time, and
browsers give one out only in a dedicated worker.

The class underneath is `Db`. `@starlingdb/core/node` and `@starlingdb/cloudflare` export it ready to
use. `@starlingdb/core/wasm` exports it for those entries, and is not meant for apps. Its TypeScript types are in
`packages/core/src/wasm.d.ts`, and `packages/ts/tests/types.ts` shows what they accept and refuse.

`packages/core/tests/web.rs` tests that class on real OPFS files, in a headless browser:

```bash
cargo install wasm-pack --locked
wasm-pack test --headless --chrome packages/core --test web
```

`packages/ts/tests/tabs.html` tests how tabs share one file, using several workers. CI runs it in
headless Chromium. To run it yourself, build the package, then run
`pnpm --filter @starlingdb/core test:browser`. The first time, run `npx playwright install chromium`
in `packages/ts`.

To watch it in a browser instead, run `python3 -m http.server 8765` in the repository's root, and
open `http://localhost:8765/packages/ts/tests/tabs.html`. Its last line should read "passed".

## Syncing through a server

`db.sync(exchange)` syncs a device with another copy, such as a server's copy. Neither copy
remembers the other between syncs, and the answering copy keeps nothing between requests.

Each request goes through `exchange`, which resolves to the other copy's `db.answerSync(request)`.
A request says which version of the protocol it speaks, as `v`. A copy refuses a later version than
it knows, with the error code `"version"`.
Requests and answers are plain JSON. `db.sync` resolves to `{ changed, same }`:

- `changed`: the records the sync changed on the device
- `same`: whether the two copies ended with the same records. They do, unless one was written to
  during the sync.

### How a sync works

The two copies compare the trees that hold their records, starting from the root. A node's hash
covers every record under it. So if the device also holds a node, the sync skips that node and
everything below it. For the other nodes, the device fetches their summaries one level at a time.
A summary holds keys and the hashes of values and children, never the records. From these, the
device works out exactly which records differ. It then fetches the other copy's version of each
one, and sends its own.

### Sync cost

A sync is one request when nothing changed. When one record changed on each side, a sync takes five
to seven requests and about 25 KB of JSON in all. This holds from 10,000 records to a million, and
only the changed records travel. To measure it, run
`cargo run --release --example bench_sync <records> <dir>`.

Every request and answer stays within 512 KB of JSON. What does not fit goes in the next request. A
record larger than that limit travels alone.

A device with no records skips the comparison and takes every record, a page at a time. A server
with no records gets every record the same way.

Some cases need no repair: a lost answer, a copy the server has never seen, or a copy restored from
a backup. Just sync again.

### On Cloudflare

[`@starlingdb/cloudflare`](packages/cloudflare) runs the server's copy in a Cloudflare Durable
Object, one for each user. A Durable Object is a Cloudflare Worker instance with its own storage.
`durableFile(ctx.storage)` is a database file kept in the object's SQLite storage. It is stored in
pages of 16 KiB, one row each, so a commit writes only the pages it touched.

```js
import { DurableObject } from "cloudflare:workers";
import { Db, durableFile } from "@starlingdb/cloudflare";

export class UserDb extends DurableObject {
  db = new Db(durableFile(this.ctx.storage), "server");
  sync(request) {
    return this.db.answerSync(request);
  }
}
```

`SyncedObject` is that object, already written for you. It adds what a real app needs: a WebSocket
that tells each device when another device changed the copy, and a way to destroy a database for good.
Extend it, and send it each device's requests:

```js
import { SyncedObject } from "@starlingdb/cloudflare";

export class UserDb extends SyncedObject {}

// in the Worker, once it knows whose object the request is for:
return userDb.fetch(request); // a POST is one request of a sync; a WebSocket upgrade listens for changes
```

|                   |                                                                                         |
| ----------------- | --------------------------------------------------------------------------------------- |
| `db`              | The copy, for your own methods to read and write.                                       |
| `fetch(request)`  | Answers a device's sync (410 once destroyed), or accepts its socket.                    |
| `sync(request)`   | One request of a sync, as a method. Returns `undefined` once destroyed.                 |
| `changed()`       | Tells every open socket to sync. Call it after one of your methods writes to `db`.      |
| `accept(...tags)` | Accepts a socket with tags. Use it in your own `fetch` that first checks who is asking. |
| `destroy()`       | Deletes what's held. Every sync is then answered 410, and sockets are closed with 4410. |
| `destroyed`       | Whether `destroy` was called.                                                           |

The server's copy writes under the device name "server", so no device may use that name. To use
another name, call `super(ctx, env, "tasks-server")` in your constructor.

`SyncedObject` speaks the protocol that the `sync` option of
[@starlingdb/worker](packages/worker) expects of a server. The four apps in [`apps/`](apps) use it.

### On your own server

On your own server, `@starlingdb/core/node` keeps the server's copy in a file on disk, under Node or
Bun. `diskFile(path)` is the file. While it is open, a `<path>.lock` file sits beside it, so no
second process on the machine can open it. `Db` is ready on import.

```js
import { Db, diskFile } from "@starlingdb/core/node";

const db = new Db(diskFile(`/data/${user}.db`), "server"); // once for each user, then kept
const reply = db.answerSync(request); // for each request a device's `db.sync` sends
```

### Over HTTP

`@starlingdb/core/http` runs the exchange over HTTP. It is the protocol that `SyncedObject` and
`@starlingdb/worker` speak:

- `handleSync(request, db)` answers a device's POST with a `Response`. It works in any runtime with
  `Request` and `Response`. It answers 400, with the reason, for a request that is not a sync
  request or that speaks a newer protocol.
- `httpExchange(url, headers, send)` is the device's side, for `db.sync`. `headers` is an object,
  or a function that gives one before each request, for a token that is renewed. `send` sends each
  request. It is `fetch` unless you pass another, such as one that keeps its own cookies.

When the server does not answer with a success, `httpExchange` throws a `SyncHttpError` that holds
the `status`, with the code `"http"`. A 410 status means the server no longer has the database, and
throws a `SyncGoneError`, with the code `"gone"`. A request that gets no answer fails with the code
`"network"`. A server with a live WebSocket sends
`CHANGED` on it, and closes it with `GONE_CLOSE_CODE`.

### Files and tests

A database's file can be any `SyncFile`: an object with six synchronous methods. `memoryFile`,
`diskFile` and `durableFile` all have them. To check a file of your own, use `checkFile` from
`@starlingdb/core/testing`. It tests the file against a model before you put a database in it.

Where the tests and examples are:

- `apps/tasks/server` is a whole Worker, with a `SyncedObject` for each account.
- `packages/ts/tests/sync.test.ts` tests the sync.
- `packages/ts/tests/files.test.ts` tests the file on disk.
- `packages/ts/tests/node.js` runs a server's copy under Node, with processes that race to open one
  file.
- `packages/cloudflare/tests/cloudflare.js` runs one in a Durable Object, on the Workers runtime
  that Miniflare runs locally.

## Syncing end-to-end encrypted

The `secret` option of `open` lets a device sync through a server that holds its records sealed
(encrypted). Whoever runs the server cannot read them. The server uses the same `answerSync` and
needs no key, because a merge compares only each field's stamp.

The device keeps two databases:

- The app's database holds the records in plain text, for queries.
- The mirror holds the records with each field's value sealed with AES-GCM. This is the copy that
  syncs. Its file has the database's name with `.sealed` added.

So sealed records still merge field by field. Collection names, IDs and field names are hidden
behind a keyed hash.

```js
import { generateSecret, open } from "@starlingdb/core";

const secret = generateSecret(); // 32 bytes, shared by the user's devices, never sent to the server
const db = await open("app.starling", { device, secret });
await db.insert("todos", "t1", { title: "Buy milk", done: false });
await db.sync(exchange);
```

The server can still see:

- how many records there are, and which are deleted
- how many fields each record has, and their sizes
- each field's stamp (a write count, and the name of the device that set it)
- when these change

So give devices random IDs as names. Opening the pair compares every record in the two databases,
which reads both files whole. Your app must share the secret between devices itself.

Each mirror also holds a key check, `key/check`: a keyed hash of a fixed text, the same on every
device with the same secret. Before a sync sends anything, it reads the server's key check with its
root. A device with another secret fails with the code `"secret"` and sends nothing, so one
mistyped secret cannot leave the user's other devices unable to read the server's copy.

`importSecret(bytes)` turns the secret into a key that never gives its bytes back. Keep that key,
not the bytes. `open` takes either, and `@starlingdb/worker` takes only the key.
`packages/ts/src/sealed.ts` has the details, and `packages/ts/tests/sealed.test.ts` has the tests.

## Where things live

Each layer uses only the layers above it. Paths are within `packages/core`.

| File                                 | What it does                                                                                                                                                                                                 |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `src/hash.rs`, `src/text.rs`         | The hash the tree is built on, and the escaping of the text it hashes                                                                                                                                        |
| `src/mst.rs`                         | Merkle search tree: get, range, put, remove, diff, and the node hashes a sync compares                                                                                                                       |
| `src/file.rs`                        | The one file a store lives in: a file on disk, an OPFS file, or bytes in memory. Each sits behind the `Storage` trait, which the simulation's disk also implements. This is the only platform-specific code. |
| `src/slots.rs`, `src/slot_format.rs` | The tree's layout in that file: reusable slots and transactions (`SlotStore`)                                                                                                                                |
| `src/records.rs`                     | A record's encoding and the merge rule (pure)                                                                                                                                                                |
| `src/query.rs`                       | Filters, ordering and counts (pure)                                                                                                                                                                          |
| `src/db.rs`                          | Collections, writes, queries and merging (`Db`)                                                                                                                                                              |
| `src/sync.rs`                        | The rules for syncing one copy with another by comparing the hashes of their trees' nodes, and the JSON they exchange                                                                                        |
| `src/api.rs`                         | `Db` as every language's binding exposes it: JSON in and out, errors with a code, and a handle that threads can share                                                                                        |
| `src/wasm.rs`, `src/wasm.d.ts`       | `api` as a JavaScript class, in the wasm build only, and its TypeScript types                                                                                                                                |

The file format is described at the top of `slots.rs` and `slot_format.rs`. A record's format is
described at the top of `records.rs`.

## Example apps

There are four web apps, each one step beyond the last. Each is a React page with its database in a
worker, and a Cloudflare Worker as its server. Each folder's README says how to run the app on your
laptop and phone.

| App                           | Shows                                                                              |
| ----------------------------- | ---------------------------------------------------------------------------------- |
| `apps/tasks`                  | One person's tasks, synced between their devices                                   |
| `apps/tasks-encrypted`        | The same, end-to-end encrypted with a `secret`: the server can't read them         |
| `apps/tasks-shared`           | Projects shared between people, with the server deciding who's in each             |
| `apps/tasks-shared-encrypted` | Shared projects, end-to-end encrypted: each project has a secret its members share |

The apps are built from these packages:

- `packages/worker` (`@starlingdb/worker`) starts each app's database worker and calls it for the
  app.
- Their servers extend `SyncedObject` from `packages/cloudflare` (`@starlingdb/cloudflare`).
- They reach the database from React with the hooks in `packages/react` (`@starlingdb/react`).
- They are styled with `packages/mono`, the Starling Mono design system as CSS and React components.

## Not here yet

- Durability of the newest commit. A commit survives an app crash as soon as `commit` returns. But
  it survives an operating system crash or a power loss only after the next commit or `close` has
  run. Such a crash can drop the last commit, and nothing older. Flushing the file to disk twice per
  commit would close the gap, but each commit would take about twice as long.
- Collecting deletions. A deleted record's ID stays retired, and its marker stays in the file.
- Telling the other tabs what a write changed. The tabs share the database, and must read it again
  to see changes.
- Writing to a damaged file. The simulation damages a file and reads it, but does not keep writing
  to it.
- Schemas, reactive reads and indexes.
- Data larger than memory, end to end. The file is paged, but every query reads its whole
  collection, and opening a sealed database reads both of its files whole. So neither scales past what a
  device can read in one go. Until a benchmark shows otherwise, the site makes no claim about it.
