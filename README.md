# StarlingDB

StarlingDB is an embedded database for apps and agents. You keep a copy for every user, device and
agent. You write to each copy on its own, then merge the copies in any order.

Each copy is one file. Your program reads and writes it in-process, with one writer at a time. Every
copy has a root hash: a hash of all its records. Two copies that hold the same records have the
same root hash. When you compare two copies, StarlingDB reads only the parts that differ.

StarlingDB is in alpha, so the file format and the API can still change. The documentation site in
`apps/docs` explains how to use it and compares it with SQLite.

| Folder                | What it is                                                                                                                           |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| `packages/core`       | The engine, a Rust crate. It is built to WebAssembly for `@starlingdb/core` and is not published itself.                             |
| `packages/ts`         | `@starlingdb/core`, the npm package: the crate built for browsers, Node, Bun and Cloudflare                                          |
| `packages/cloudflare` | `@starlingdb/cloudflare`: a database file kept in a Durable Object's storage, and `SyncedObject`, the sync server                    |
| `apps/docs`           | The documentation site, for TypeScript. Its pages show code from `apps/docs/snippets`, which `bun run --filter docs check` compiles. |

```bash
cargo test --release --workspace
SIM_SEEDS=5000 cargo test --release --test simulation        # the simulation, over more seeds than the default 100
cargo run --release --example bench_queries 10000            # the same queries on StarlingDB and on SQLite
cargo run --release --example bench_crud 10000 "$(mktemp -d)"    # timings of everyday reads, writes and syncs
```

`packages/core/tests/simulation.rs` is a deterministic simulation. It runs three copies of a
database on disks held in memory. One seeded random number generator decides every event:

- each write, merge, sync request and answer
- late or repeated delivery
- disk failures
- what a crash loses

After every step, the simulation checks each copy against a model. Each copy must recover from every
crash with every write it acknowledged, and all copies must converge. Last, the simulation damages bytes
of each file. The file must then either refuse to be read or read back what it held. If a seed
fails, the test prints it. To replay that run exactly, set `SIM_SEED=<seed>`.

## In a browser

The same crate builds to WebAssembly. In the browser, the database file lives in the origin private
file system (OPFS). `packages/ts` is the npm package of that build:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --root target/tools --locked   # the version in Cargo.lock
bun install
bun run --filter @starlingdb/core build      # compiles the crate into packages/ts/dist
bun run --filter @starlingdb/core test       # what the TypeScript types accept and refuse, then the sync and server tests
bun run --filter docs dev                    # the documentation site, which needs the package built
bun fmt --check && bun lint                  # formatting, lint and types, across the repository
```

The entry point is `open(name, { device })` in `packages/ts/src/index.ts`. It returns a `SharedDb`,
which every tab of an app shares. Its `use(run)` waits for the file, then calls `run` with the `Db`
below. The tabs pass the file between them. They must, because only one synchronous file handle can
be open on a file at a time, and browsers give one out only in a dedicated worker.

The class that reads and writes a file is `Db`, and its calls are synchronous.
`@starlingdb/core/node` and `@starlingdb/cloudflare` export it ready to use. `@starlingdb/core/wasm`
exports it for those entries, and is not meant for apps. Its TypeScript types are in
`packages/core/src/wasm.d.ts`, and `packages/ts/tests/types.ts` shows what they accept and refuse.

`packages/core/tests/web.rs` tests that class on real OPFS files, in a headless browser:

```bash
cargo install wasm-pack --locked
wasm-pack test --headless --chrome packages/core --test web
```

`packages/ts/tests/tabs.html` tests how tabs share one file, using several workers. CI runs it in
headless Chromium. To run it yourself, build the package, then run
`bun run --filter @starlingdb/core test:browser`. The first time, run `npx playwright install chromium`
in `packages/ts`.

To watch it in a browser instead, run `python3 -m http.server 8765` in the repository's root, and
open `http://localhost:8765/packages/ts/tests/tabs.html`. Its last line should read "passed".

## Syncing through a server

`sync(db, exchange)` syncs a device with another copy, such as a server's copy. `db` is a `SharedDb`
or a `Db`. It runs `db.startSync` and `db.syncStep`, and waits for each answer between them. Neither
copy remembers the other between syncs, and the answering copy keeps nothing between requests.

Each request goes through `exchange`, which resolves to the other copy's `db.answerSync(request)`.
A request says which version of the protocol it speaks, as `v`. A copy refuses another version than
its own, with the error code `"version"`.
Requests and answers are plain JSON.

- `sync(db, exchange, { onChange })` calls `onChange` with the records each answer changed on the
  device. They are already saved, even if the sync then fails.
- `sync` resolves to `{ same }`: whether the two copies ended with the same records. They do,
  unless one was written to during the sync.

### How a sync works

Records have an order: by collection, then by ID. The device names a range of them, and sends the
fingerprint of what it holds there. It starts with one range for everything. If the server holds the
same there, that range is done. If not, the server cuts the range into parts and sends its own
fingerprint of each, and the device asks about the parts that differ. Once a part holds 64 records or
fewer, the server lists them, with the stamp of each field but not the values. From these, the device
works out exactly which fields each copy lacks. It then fetches some and sends others.

A fingerprint is a hash of a sum: the hashes of the records, added up. A sum is cheap to keep up to
date. The file is a B+tree, and each entry of its upper pages holds the sum of the records below it.
This way to sync is called
[range-based set reconciliation](https://arxiv.org/abs/2212.13567). The top of `sync.rs` describes the
protocol.

### Sync cost

A sync is one request when nothing changed. When one record changed on each side, a sync takes four
or five requests and 10 to 20 KB of JSON in all. This holds from 10,000 records to a million, and
only the changed records travel. To measure it, run
`cargo run --release --example bench_sync <records> <dir>`.

Every request and answer stays within 512 KB of JSON. What does not fit goes in the next request. A
record larger than that limit travels alone.

Every sync works the same way, even if one copy has no records. The device compares, trades the
records that differ, and repeats until both roots are the same. Each comparison stops at about 512 KB
of lists, and the next one finds the rest. So a sync that moves many records, such as a
first one, holds little of them in memory at a time.

Some cases need no repair: a lost answer, or a copy the server has never seen. Just sync again.

After you restore a copy from a backup, sync it before you write to it. Otherwise a new write can get
the same stamp as one made after the backup, and a merge may keep the older of the two.

### On Cloudflare

[`@starlingdb/cloudflare`](packages/cloudflare) runs the server's copy in a Cloudflare Durable
Object, one for each user. A Durable Object is a Cloudflare Worker instance with its own storage.
`SyncedObject` is that object. It keeps the database's file in the object's SQLite storage, in pages
of 16 KiB, one row each, so a commit writes only the pages it touched. It answers each sync, tells
each device on a WebSocket when another device changed the copy, and can destroy a database for
good. Extend it, and send it each device's requests:

```js
import { SyncedObject } from "@starlingdb/cloudflare";

export class UserDb extends SyncedObject {
  constructor(ctx, env) {
    super(ctx, env, "tasks-server"); // the name this copy writes under, which no device may use
  }
}

// in the Worker, once it knows whose object the request is for:
return userDb.fetch(request); // a POST is one request of a sync; a WebSocket upgrade listens for changes
```

|                   |                                                                                         |
| ----------------- | --------------------------------------------------------------------------------------- |
| `db`              | The copy, for your own methods to read and write.                                       |
| `fetch(request)`  | Answers a device's sync (410 once destroyed), or accepts its socket.                    |
| `changed()`       | Tells every open socket to sync. Call it after one of your methods writes to `db`.      |
| `accept(...tags)` | Accepts a socket with tags. Use it in your own `fetch` that first checks who is asking. |
| `destroy()`       | Deletes what's held. Every sync is then answered 410, and sockets are closed with 4410. |
| `destroyed`       | Whether `destroy` was called.                                                           |

`SyncedObject` speaks the protocol that the `sync` option of
[@starlingdb/worker](packages/worker) expects of a server. The two apps in [`apps/`](apps) use it.

### On your own server

On your own server, `@starlingdb/core/node` keeps the server's copy in a file on disk, under Node or
Bun. `diskFile(path)` is the file. While it is open, a `<path>.lock` file sits beside it, so no
second process on the machine can open it. `Db` is ready on import.

```js
import { Db, diskFile } from "@starlingdb/core/node";

const db = new Db(diskFile(`/data/${user}.db`), "server"); // once for each user, then kept
const reply = db.answerSync(request); // for each request a device's `sync` sends
```

### Over HTTP

`@starlingdb/core/http` runs the exchange over HTTP. It is the protocol that `SyncedObject` and
`@starlingdb/worker` speak:

- `handleSync(request, db)` answers a device's POST with a `Response`. It works in any runtime with
  `Request` and `Response`. It answers 400, with the reason, for a request that is not a sync
  request or that speaks a newer protocol.
- `httpExchange(url, headers, send)` is the device's side, for `sync`. `headers` is an object,
  or a function that gives one before each request, for a token that is renewed. `send` sends each
  request. It is `fetch` unless you pass another, such as one that keeps its own cookies.

When the server does not answer with a success, `httpExchange` throws an error with the code
`"http"` and the server's `status`. A 410 status means the server no longer has the database, and
throws an error with the code `"gone"`. A request that gets no answer fails with the code
`"network"`. A server with a live WebSocket sends
`CHANGED` on it, and closes it with `GONE_CLOSE_CODE`.

### Files and tests

A database's file can be any `SyncFile`: an object with six synchronous methods. `memoryFile` and
`diskFile` both have them. To check a file of your own, use `checkFile` from
`@starlingdb/core/testing`. It tests the file against a model before you put a database in it.

Where the tests and examples are:

- `apps/tasks/server` is a whole Worker, with a `SyncedObject` for each account.
- `packages/ts/tests/sync.test.ts` tests the sync.
- `packages/ts/tests/open.test.ts` tests databases in memory, and several that share one file.
- `packages/ts/tests/files.test.ts` tests the file on disk.
- `packages/ts/tests/node.js` runs a server's copy under Node, with processes that race to open one
  file.
- `packages/cloudflare/tests/cloudflare.js` runs one in a Durable Object, on the Workers runtime
  that Miniflare runs locally.

## Where things live

Each layer uses only the layers above it. Paths are within `packages/core`.

| File                           | What it does                                                                                                                                                                                                    |
| ------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/hash.rs`                  | The hash of a record, and the sum of the hashes of many                                                                                                                                                         |
| `src/file.rs`                  | The one file a database lives in: a file on disk, an OPFS file, or bytes in memory. Each sits behind the `Storage` trait, which the simulation's disk also implements. This is the only platform-specific code. |
| `src/pages.rs`                 | A sorted map of bytes in that file: a copy-on-write B+tree with transactions, which knows the sum of any range                                                                                                  |
| `src/records.rs`               | A record's encoding and the merge rule (pure)                                                                                                                                                                   |
| `src/keys.rs`                  | A record's key in the map                                                                                                                                                                                       |
| `src/query.rs`                 | Filters, ordering and counts (pure)                                                                                                                                                                             |
| `src/db.rs`                    | Collections, writes, queries and merging (`Db`)                                                                                                                                                                 |
| `src/sync.rs`                  | The rules for syncing one copy with another by comparing ranges, and the JSON they exchange                                                                                                                     |
| `src/api.rs`                   | `Db` as every language's binding exposes it: JSON in and out, errors with a code, and a handle to share                                                                                                         |
| `src/wasm.rs`, `src/wasm.d.ts` | `api` as a JavaScript class, in the wasm build only, and its TypeScript types                                                                                                                                   |

The file format is described at the top of `pages.rs` and `keys.rs`. A record's format is
described at the top of `records.rs`.

## Example apps

There are two web apps, the second one step beyond the first. Each is a React page with its database
in a worker, and a Cloudflare Worker as its server. Each folder's README says how to run the app on
your laptop and phone.

| App                 | Shows                                                                  |
| ------------------- | ---------------------------------------------------------------------- |
| `apps/tasks`        | One person's tasks, synced between their devices                       |
| `apps/tasks-shared` | Projects shared between people, with the server deciding who's in each |
| `scripts`           | Bun scripts that build `@starlingdb/core` and publish the packages.    |

The apps are built from these packages:

- `packages/worker` (`@starlingdb/worker`) starts each app's database worker and calls it for the
  app.
- Their servers extend `SyncedObject` from `packages/cloudflare` (`@starlingdb/cloudflare`).
- They reach the database from React with the hooks in `packages/react` (`@starlingdb/react`).
- They are styled with `packages/mono`, the Starling Mono design system as CSS and React components.

## Not here yet

- Safety from a power cut in Rust on macOS. Each commit is synced with `fdatasync`, which survives an
  operating system crash but doesn't empty the drive's own cache. So a power cut can still drop recent
  commits. `F_FULLFSYNC` would close the gap, but each commit would take about 3 ms instead of 0.1 ms.
- Collecting deletions. A deleted record's ID stays retired, and its marker stays in the file.
- Telling the other tabs what a write changed. The tabs share the database, and must read it again
  to see changes.
- Writing to a damaged file. The simulation damages a file and reads it, but does not keep writing
  to it.
- Schemas, reactive reads and indexes.
- Data larger than memory, end to end. The file is paged, but every query reads its whole
  collection. So a collection does not scale past what a device can read in one go. Until a benchmark
  shows otherwise, the site makes no claim about it.

## Releasing

Merging a version bump to `main` publishes the npm packages. They share one version. In a pull
request:

```bash
for package in cloudflare react ts worker; do
  (cd packages/$package && bun pm version minor --no-git-tag-version) # or patch, major
done
```

1. Set the same version in `packages/core/Cargo.toml`, then run `cargo update -p starlingdb --offline`
   to update `Cargo.lock`.
2. In `CHANGELOG.md`, rename "Unreleased" to the version and the date, such as `0.3.0 — 2027-01-15`.

Once it merges, `.github/workflows/publish.yml` publishes each package whose version npm doesn't have
yet. Then it creates the `v` tag and a GitHub release, with that section of the changelog as its notes.
Don't push tags by hand. If a release fails partway, rerun the failed job, and it publishes the rest.

The workflow signs in with npm trusted publishing, so there is no token. On npm, each package needs a
trusted publisher that names `byearlybird/starlingdb`, `publish.yml` and the `npm` environment, and
allows `npm publish`. A new package has to be published once by hand first.
