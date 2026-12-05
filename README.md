# StarlingDB

The embedded database for apps and agents. Copies for every user, device, and agent. Write to
each on its own; merge them in any order.

Each copy is one file, read and written in-process by one writer. Two copies holding the same
records have the same root hash, and comparing two copies reads only the parts that differ.

Alpha: the file format and the API can still change. `FEATURES.md` compares it with SQLite, and
the documentation site in `apps/docs` is the guide to using it.

| Folder                | What it is                                                                                                                                                               |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `packages/core`       | The Rust crate, `starlingdb`                                                                                                                                             |
| `packages/derive`     | Its derive macro, `starlingdb-derive`                                                                                                                                    |
| `packages/cli`        | `starlingdb`, a command line tool that reads, writes, branches, diffs and merges database files, printing JSON                                                           |
| `packages/ts`         | `@starlingdb/core`, the npm package: the crate built for browsers, Node, Bun and Cloudflare                                                                              |
| `packages/cloudflare` | `@starlingdb/cloudflare`: a database's file in a Durable Object's storage, and `SyncedObject`, the sync server                                                           |
| `packages/editor`     | `@starlingdb/editor`, an editor for a database's records in the page                                                                                                     |
| `apps/docs`           | The documentation site. Its pages show code from `apps/docs/snippets` and `packages/core/examples/guide_*.rs`, which `pnpm --filter docs check` and `cargo test` compile |

```bash
cargo test --release --workspace
SIM_SEEDS=5000 cargo test --release --test simulation        # the simulation, over more seeds than the default 100
cargo run --example todos                                    # the API: write, query, merge
cargo run --release --example bench_store 10000 "$(mktemp -d)"   # timings of the store under it, as JSON
cargo run --release --example bench_queries 10000            # the same queries here and on SQLite
cargo run --release --example bench_crud 10000 "$(mktemp -d)"    # timings of everyday reads, writes and merges
```

`packages/core/tests/simulation.rs` is a deterministic simulation: three copies of a database on disks held in
memory, with one seeded random number generator deciding every write, merge, sync request and
answer, late or repeated delivery, disk failure and what a crash loses. Each copy is checked against a model after every
step, must come back from every crash holding a state it acknowledged, and all must converge.
Last, bytes of each file are damaged, and the file must refuse to be read or read back what it
held. A failing seed is printed, and replays the same way with `SIM_SEED=<seed>`.

## From a shell

`starlingdb` works on a database file from a shell, for people and for coding agents. Every command
prints JSON, and opens the file only for as long as it runs, so several programs can take turns on
one file.

```bash
cargo install --path packages/cli        # installs `starlingdb`
starlingdb help                          # every command, the query and write JSON, and the output's shape

starlingdb write todos.starling '{ "op": "insert", "collection": "todos", "id": "t1", "values": { "title": "Buy milk", "done": false } }'
starlingdb describe todos.starling       # collections, their fields, sample records and the root
starlingdb query todos.starling todos '{ "where": { "done": false } }'

starlingdb branch todos.starling mine.starling   # a copy to work on
starlingdb write mine.starling '{ "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } }'
starlingdb changes mine.starling                 # what the copy changed since it was made, field by field
starlingdb merge todos.starling mine.starling --dry-run
starlingdb merge todos.starling mine.starling
```

`diff` compares any two files, `verify` checks one for damage, and `dump` prints every record with
its stamps, one a line. Each `write` stamps its fields with a device name made for that run alone,
so a file copied by any means merges with the copy it came from. A branch keeps its starting point
in `<file>.base`, which `changes` compares with, and each merge between the branch and the file it
came from moves it to where the two then agree. A merge never stops to ask, so `merge` lists the edits it drops in
`conflicts`: where both files set a field since they last agreed, or one deleted a record the
other edited. `packages/cli/tests/cli.rs` runs the built tool: two branches edit the
same records, and merge in either order to the same root.

### With git

A database file can live in a git repository. Git cannot merge it as text, but it can hand the
merge to `starlingdb`, which keeps both sides' edits and prints the conflicts it settled, and show
each commit's changes as records rather than "binary files differ":

```bash
# .gitattributes, committed
*.starling merge=starling diff=starling
# .gitignore: a branch's starting point stays on the machine that made it
*.starling.base*

# once in each clone: git keeps drivers in a clone's own config
git config merge.starling.driver 'starlingdb merge %A %B --base=%O >&2'
git config diff.starling.textconv 'starlingdb dump'
```

Git passes the common ancestor as `%O`, so `conflicts` compares with where both branches started.
A clone without the driver, and GitHub's merge button, which runs none, see a conflict in a binary
file instead: merge on your own machine, or by hand from the three versions git keeps while it
waits, `git show :1:<file>` (the ancestor), `:2:` (ours) and `:3:` (theirs). Git keeps a copy of
a binary file for each commit that changes it, so a large database that changes often grows the
repository.

## In a browser

The same crate builds to WebAssembly, with its file in the origin private file system (OPFS).
`packages/ts` is the npm package of that build:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --root target/tools --locked   # the version in Cargo.lock
pnpm install
pnpm --filter @starlingdb/core build      # compiles the crate into packages/ts/dist
pnpm --filter @starlingdb/core test       # what the TypeScript types accept and refuse, then the sync and server tests
pnpm --filter docs dev               # the documentation site, which needs the package built
pnpm exec vp check                    # formatting, lint and types, across the repository
```

`open(name, device)` in `packages/ts/src/index.ts` is the entry point: a database that every tab
of an app shares, whose calls each return a promise. The tabs pass the file between them, since
only one synchronous file handle can be open on a file at a time, and browsers give one out only
in a dedicated worker. The class under it is exported as `@starlingdb/core/wasm`, and its TypeScript
types are `packages/core/src/wasm.d.ts`; `packages/ts/tests/types.ts` shows what they accept and
refuse.

`packages/core/tests/web.rs` tests that class on real OPFS files, in a headless browser:

```bash
cargo install wasm-pack --locked
wasm-pack test --headless --chrome packages/core --test web
```

`packages/ts/tests/tabs.html` tests the sharing between tabs with several workers on one file:
build the package, run `python3 -m http.server 8765` in the repository's root and open
`http://localhost:8765/packages/ts/tests/tabs.html`, whose last line reads "passed".

## Syncing through a server

`db.sync(exchange)` syncs a device with another copy, such as a server's. Neither remembers the
other between syncs, and the copy that answers keeps nothing between requests. Each request goes
through `exchange`, which resolves to the other copy's `answerSync(db, request)`. Requests and
answers are plain JSON. It resolves to `{ changed, same }`: the records the sync changed on the
device, and whether the two copies ended with the same records, which they do unless one was
written to meanwhile.

The two compare the trees their records are held in, from the root down. A node's hash covers
every record under it, so a node the device also holds is skipped with everything below it. The
device fetches the summaries of the other nodes a level at a time (keys, and the hashes of values
and children, never the records), works out exactly which records differ, then fetches the other
copy's version of each and sends its own.

A sync is one request when nothing changed. When one record changed on each side, it is five to
seven requests and about 25 KB of JSON in all, from 10,000 records to a million, and only those
records travel (`cargo run --release --example bench_sync <records> <dir>` measures it). Every
request and answer stays within 512 KB of JSON; what does not fit goes in the next request, and a
record larger than that travels alone. A
device with no records skips the comparing and takes every record a page at a time, and a server
with none is sent every record the same way. A lost answer, a copy the server has never seen and a copy restored from a backup need no
repair: sync again.

[`@starlingdb/cloudflare`](packages/cloudflare) runs that copy in a Cloudflare Durable Object, one for each user:
`durableFile(ctx.storage)` is a database's file kept in the object's SQLite storage, in pages of
16 KiB, a row each, so a commit writes only the pages it touched.

```js
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile } from "@starlingdb/cloudflare";

export class UserDb extends DurableObject {
  db = new Db(durableFile(this.ctx.storage), "server");
  sync(request) {
    return answerSync(this.db, request);
  }
}
```

`SyncedObject` is that object written for you, with what a real app adds: a WebSocket that tells
each device when another changed the copy, and a way to close a database for good. Extend it, and
send it each device's requests:

```js
import { SyncedObject } from "@starlingdb/cloudflare";

export class UserDb extends SyncedObject {}

// in the Worker, once it knows whose object the request is for:
return userDb.fetch(request); // a POST is one request of a sync; a WebSocket upgrade hears of changes
```

|                   |                                                                                         |
| ----------------- | --------------------------------------------------------------------------------------- |
| `db`              | The copy, for methods of your own to read and write.                                    |
| `fetch(request)`  | Answers a device's sync (410 once closed), or accepts its socket.                       |
| `sync(request)`   | One request of a sync, as a method: `undefined` once closed.                            |
| `changed()`       | Tells every open socket to sync. Call it after a method of yours writes to `db`.        |
| `accept(...tags)` | Accepts a socket with tags, for a `fetch` of your own that checks who is asking first.  |
| `close()`         | Deletes what's held. Every sync is then answered 410, and sockets are closed with 4410. |

The copy writes under the name "server", which no device may share. A constructor that calls
`super(ctx, env, "tasks-server")` gives it another.

It speaks what [@starlingdb/worker](packages/worker)'s `sync` option expects of a server. The four
apps in [`apps/`](apps) use it.

On a server of your own, `@starlingdb/core/node` keeps that copy in a file on disk, under Node or Bun:
`diskFile(path)` is the file, with a `<path>.lock` beside it while it is open so that no second
process on the machine opens it too. `Db` is ready on import.

```js
import { Db, answerSync, diskFile } from "@starlingdb/core/node";

const db = new Db(diskFile(`/data/${user}.db`), "server"); // once for each user, then kept
const reply = answerSync(db, request); // for each request a device's `db.sync` sends
```

`@starlingdb/core/http` is that exchange over HTTP, the protocol `SyncedObject` and
`@starlingdb/worker` speak: `handleSync(request, db)` answers a device's POST with a `Response`, in
any runtime with `Request` and `Response`, and `httpExchange(url, headers)` is the device's side,
for `db.sync`. 410 says the server no longer has the database; a server with a live WebSocket sends
`CHANGED` on it, and closes it with `GONE_CLOSE_CODE`.

A database's file is any `SyncFile`: six synchronous methods, as `memoryFile`, `diskFile` and
`durableFile` have. `checkFile` from `@starlingdb/core/testing` checks a file of your own against a
model of one before a database is put in it.

`apps/tasks/server` is a whole Worker, a `SyncedObject` for each account. In `packages/ts/tests`,
`sync.test.ts` tests the sync and `files.test.ts` the file on disk; and `node.js` runs a server's copy under Node, with processes that race to open one file.
`packages/cloudflare/tests/cloudflare.js` runs one in a Durable Object, on the Workers runtime that
Miniflare runs locally.

In Rust, `db.sync_with(|request| …)` and `db.answer_sync(&request)` are the same sync, by the rules
in `src/sync.rs`. `SyncRequest`, `SyncReply` and `Change` each have a `to_json` and a `from_json`,
the same JSON in Rust and JavaScript, so a server in one answers a device in the other.

## Syncing end-to-end encrypted

`sealed(app, mirror, secret)` from `@starlingdb/core` syncs a device through a server that holds its
records sealed, so whoever runs the server cannot read them. The server is the same `answerSync`
and needs no key, since a merge compares only the stamp of each field. The device keeps two
databases: `app` holds the records in plain text, for queries, and `mirror` holds them with each
field's value sealed with AES-GCM, and is the copy that syncs. So sealed records merge field by
field too. Collections, IDs and field names are hidden behind a keyed hash.

```js
import { generateSecret, open, sealed } from "@starlingdb/core";

const secret = generateSecret(); // 32 bytes, shared by the user's devices, never sent to the server
const db = await sealed(
  await open("app.starling", device),
  await open("app.sealed", device),
  secret,
);
await db.insert("todos", "t1", { title: "Buy milk", done: false });
await db.sync(exchange);
```

The server still sees how many records there are and which are deleted, how many fields each has
and their sizes, each field's stamp (a write count, and the name of the device that set it) and
when they change: name devices with a random ID. Opening the pair compares every record of the
two, which reads both files whole.
Sharing the secret between devices is left to the app. `packages/ts/src/sealed.ts` has the details,
and `packages/ts/tests/sealed.test.ts` the tests.

## Where things live

Each layer uses only the ones above it. Paths are within `packages/core`.

| File                                 | What it does                                                                                                                                                                                       |
| ------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/hash.rs`, `src/text.rs`         | The hash the tree is built on, and the escaping of the text it hashes                                                                                                                              |
| `src/mst.rs`                         | Merkle search tree: get, range, put, remove, diff, and the node hashes a sync compares                                                                                                             |
| `src/file.rs`                        | The one file a store lives in, and the only platform-specific code: a file on disk, an OPFS file, or bytes in memory, each behind the `Storage` trait, which the simulation's disk also implements |
| `src/slots.rs`, `src/slot_format.rs` | The tree's layout in that file: reusable slots and transactions (`SlotStore`)                                                                                                                      |
| `src/records.rs`                     | A record's encoding and the merge rule (pure)                                                                                                                                                      |
| `src/query.rs`                       | Filters, ordering and counts (pure)                                                                                                                                                                |
| `src/db.rs`                          | Collections, writes, queries and merging (`Db`)                                                                                                                                                    |
| `src/sync.rs`                        | The rules by which one copy syncs with another, by comparing the hashes of their trees' nodes, and their JSON                                                                                      |
| `src/typed.rs`, `../derive`          | The same operations checked against a Rust record type, a layer over `Db`, and its `#[derive(Collection)]`                                                                                         |
| `src/wasm.rs`, `src/wasm.d.ts`       | `Db` as a JavaScript class, in the wasm build only, and its TypeScript types                                                                                                                       |

The format of the file is described at the top of `slots.rs` and `slot_format.rs`, and a record's
at the top of `records.rs`.

## Example apps

Four web apps, a step apart, each a React page with its database in a worker and a Cloudflare
Worker as its server. Each folder's README says how to run it on your laptop and phone.

| App                           | Shows                                                                              |
| ----------------------------- | ---------------------------------------------------------------------------------- |
| `apps/tasks`                  | One person's tasks, synced between their devices                                   |
| `apps/tasks-encrypted`        | The same, end-to-end encrypted with `sealed`: the server can't read them           |
| `apps/tasks-shared`           | Projects shared between people, with the server deciding who's in each             |
| `apps/tasks-shared-encrypted` | Shared projects, end-to-end encrypted: each project has a secret its members share |

They run their databases with `packages/worker` (`@starlingdb/worker`), which starts the worker and
calls it for them; their servers extend `SyncedObject` from `packages/cloudflare` (`@starlingdb/cloudflare`);
they reach them from React with `packages/react` (`@starlingdb/react`)'s hooks;
and they're styled with `packages/mono`, the Starling Mono design system as CSS and React
components.

## Not here yet

- Durability of the newest commit. A commit survives the app crashing as soon as `commit`
  returns. It survives the operating system crashing, or the power going, only once the next
  commit or `close` has run: such a crash can drop the last commit, and nothing older. Syncing
  twice a commit would close the gap, at about twice the time for each commit.
- Collecting deletions: a deleted record's ID stays retired and its marker stays in the file.
- Telling the other tabs what a write changed: they share the database, and read it again to see.
- Writing to a damaged file: the simulation damages a file and reads it, but does not go on writing to it.
- Schemas, reactive reads and indexes.
