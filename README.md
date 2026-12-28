# StarlingDB

StarlingDB is an embedded database for apps and agents. You keep a copy for every user, device and
agent. You write to each copy on its own, then merge the copies in any order.

Each copy is one file. Your program reads and writes it in-process, with one writer at a time. Every
copy has a root hash: a hash of all its records. Two copies that hold the same records have the
same root hash. When you compare two copies, StarlingDB reads only the parts that differ.

StarlingDB is in alpha, so the file format and the API can still change. The documentation site in
`apps/docs` explains how to use it and compares it with SQLite.

| Folder          | What it is                                                                                                       |
| --------------- | ---------------------------------------------------------------------------------------------------------------- |
| `packages/core` | The engine, a Rust crate. It is built to WebAssembly for `@byearlybird/starling-db` and is not published itself. |
| `packages/ts`   | `@byearlybird/starling-db`, the npm package: the crate built for browsers, Node and Bun                          |
| `apps/docs`     | The documentation site. Its pages show code from `apps/docs/snippets`, which `bun lint` type checks.             |

For a web app, [Starling](https://github.com/byearlybird/starling) builds on StarlingDB: a server with
user accounts, and a client with a ready-made worker, React hooks and encryption.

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
bun run --filter @byearlybird/starling-db build      # compiles the crate into packages/ts/dist
bun run --filter @byearlybird/starling-db test       # what the TypeScript types accept and refuse, then the sync and server tests
bun run --filter docs dev                    # the documentation site, which needs the package built
bun fmt --check && bun lint                  # formatting, lint and types, across the repository
```

The entry point is `open(name)` in `packages/ts/src/index.ts`. It returns a `SharedDb`,
which every tab of an app shares. Its `use(run)` waits for the file, then calls `run` with the `Db`
below. The tabs pass the file between them. They must, because only one synchronous file handle can
be open on a file at a time, and browsers give one out only in a dedicated worker.

The class that reads and writes a file is `Db`, and its calls are synchronous.
`@byearlybird/starling-db/node` exports it ready to use. `@byearlybird/starling-db/wasm` exports it for a runtime that
no entry covers, and is not meant for apps. Its TypeScript types are in
`packages/core/src/wasm.d.ts`, and `packages/ts/tests/types.ts` shows what they accept and refuse.

`packages/core/tests/web.rs` tests that class on real OPFS files, in a headless browser:

```bash
cargo install wasm-pack --locked
wasm-pack test --headless --chrome packages/core --test web
```

`packages/ts/tests/tabs.html` tests how tabs share one file, using several workers. CI runs it in
headless Chromium. To run it yourself, build the package, then run
`bun run --filter @byearlybird/starling-db test:browser`. The first time, run `npx playwright install chromium`
in `packages/ts`.

To watch the tabs in a browser instead, run `python3 -m http.server 8765` in the repository's root, and
open `http://localhost:8765/packages/ts/tests/tabs.html`. Its last line should read "passed".

`packages/ts/bench` times StarlingDB and SQLite on the same records. Both are WebAssembly in headless
Chromium, with their files in OPFS. Build the package, then run
`bun run --filter @byearlybird/starling-db bench`. It takes about a minute, and prints a table.

## Syncing through a server

`sync(db, exchange)` syncs a device with another copy, such as a server's copy. `db` is a `SharedDb`
or a `Db`. It runs `db.startSync` and `db.syncStep`, and waits for each answer between them. Neither
copy remembers the other between syncs, and the answering copy keeps nothing between requests.

Each request goes through `exchange`, which returns the other copy's `db.answerSync(request)`, or
a promise of it.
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

### On your own server

On your own server, `@byearlybird/starling-db/node` keeps the server's copy in a file on disk, under Node or
Bun. `diskFile(path)` is the file. While it is open, a `<path>.lock` file sits beside it, so no
second process on the machine can open it. `Db` is ready on import.

```js
import { Db, diskFile } from "@byearlybird/starling-db/node";

const db = new Db(diskFile(`/data/${user}.db`), "server"); // once for each user, then kept
const reply = db.answerSync(request); // for each request a device's `sync` sends
```

### Files and tests

A database's file can be any `SyncFile`: an object with five synchronous methods. `memoryFile` and
`diskFile` both have them. To check a file of your own, use `checkFile` from
`@byearlybird/starling-db/testing`. It tests the file against a model before you put a database in it.

Where the tests are:

- `packages/ts/tests/sync.test.ts` tests the sync.
- `packages/ts/tests/open.test.ts` tests databases in memory, and several that share one file.
- `packages/ts/tests/files.test.ts` tests the file on disk.
- `packages/ts/tests/node.js` runs a server's copy under Node, with processes that race to open one
  file.

## Where things live

Each layer uses only the layers above it. Paths are within `packages/core`.

| File                           | What it does                                                                                                                                                                            |
| ------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/hash.rs`                  | The hash of a record, and the sum of the hashes of many                                                                                                                                 |
| `src/file.rs`                  | The one file a database lives in, behind the `Storage` trait. JavaScript's files implement it here, and the tests' own files implement it too. This is the only platform-specific code. |
| `src/pages.rs`                 | A sorted map of bytes in that file: a copy-on-write B+tree with transactions, which knows the sum of any range                                                                          |
| `src/records.rs`               | A record's encoding and the merge rule (pure)                                                                                                                                           |
| `src/keys.rs`                  | A record's key in the map                                                                                                                                                               |
| `src/query.rs`                 | Filters, ordering and counts (pure)                                                                                                                                                     |
| `src/db.rs`                    | Collections, writes, queries and merging (`Db`)                                                                                                                                         |
| `src/sync.rs`                  | The rules for syncing one copy with another by comparing ranges, and the JSON they exchange                                                                                             |
| `src/api.rs`                   | `Db` as JavaScript's binding exposes it: JSON in and out, errors with a code, and transactions that last between calls                                                                  |
| `src/wasm.rs`, `src/wasm.d.ts` | `api` as a JavaScript class, in the wasm build only, and its TypeScript types                                                                                                           |

The file format is described at the top of `pages.rs` and `keys.rs`. A record's format is
described at the top of `records.rs`.

`tests/support/rust.rs` holds the calls that only a Rust program needs, such as opening a file on disk.
The engine's tests and benchmarks use them. They are the start of a Rust API, for when there is one.

## Not here yet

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

Merging a version bump to `main` publishes `@byearlybird/starling-db`. In a pull request:

1. Set the new version in `packages/ts/package.json` and `packages/core/Cargo.toml`, then run
   `cargo update -p starling-db --offline` to update `Cargo.lock`.
2. In `CHANGELOG.md`, rename "Unreleased" to the version and the date, such as `0.3.0 — 2027-01-15`.

Once it merges, `.github/workflows/publish.yml` publishes it, then creates the `v` tag and a GitHub
release, with that section of the changelog as its notes. Don't push tags by hand. If a release fails
partway, rerun the failed job. The top of that file says how it signs in to npm.
