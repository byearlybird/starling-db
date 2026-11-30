# starlingdb

An embedded, single-user database that merges: one file, read and written in-process by one
writer, whose records merge with any other copy's. Two stores holding the same records have the
same root hash, and comparing two stores reads only the parts that differ.

Alpha: the file format and the API can still change. `FEATURES.md` compares it with SQLite, and
the documentation site in `apps/docs` is the guide to using it.

| Folder | What it is |
| --- | --- |
| `packages/core` | The Rust crate, `starlingdb` |
| `packages/derive` | Its derive macro, `starlingdb-derive` |
| `packages/ts` | The npm package: the crate built for browsers, Node, Bun and Cloudflare |
| `packages/editor` | `starlingdb-editor`, an editor for a database's records in the page |
| `apps/docs` | The documentation site. Its pages show code from `apps/docs/snippets` and `packages/core/examples/guide_*.rs`, which `bun run --filter docs check` and `cargo test` compile |
| `examples/web` | The JavaScript API, running in a page |
| `examples/cloudflare` | A sync server in a Cloudflare Durable Object, and two devices syncing through it |

```bash
cargo test --release --workspace
SIM_SEEDS=5000 cargo test --release --test simulation        # the simulation, over more seeds than the default 100
cargo run --example todos                                    # the API: write, query, merge
cargo run --release --example bench_store 10000 "$(mktemp -d)"   # timings of the store under it, as JSON
cargo run --release --example bench_queries 10000            # the same queries here and on SQLite
cargo run --release --example bench_crud 10000 "$(mktemp -d)"    # timings of everyday reads, writes and merges
```

`packages/core/tests/simulation.rs` is a deterministic simulation: three copies of a database on disks held in
memory, with one seeded random number generator deciding every write, merge, late or repeated
delivery, disk failure and what a crash loses. Each copy is checked against a model after every
step, must come back from every crash holding a state it acknowledged, and all must converge.
Last, bytes of each file are damaged, and the file must refuse to be read or read back what it
held. A failing seed is printed, and replays the same way with `SIM_SEED=<seed>`.

## In a browser

The same crate builds to WebAssembly, with its file in the origin private file system (OPFS).
`packages/ts` is the npm package of that build:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --root target/tools --locked   # the version in Cargo.lock
bun install
bun run --filter starlingdb build      # compiles the crate into packages/ts/dist
bun run --filter starlingdb test       # what the TypeScript types accept and refuse, then the sync and server tests
bun run --filter docs dev               # the documentation site, which needs the package built
python3 -m http.server 8765             # then open http://localhost:8765/examples/web/
```

`open(name, device)` in `packages/ts/src/index.ts` is the entry point: a database that every tab
of an app shares, whose calls each return a promise. The tabs pass the file between them, since
only one synchronous file handle can be open on a file at a time, and browsers give one out only
in a dedicated worker. The class under it is exported as `starlingdb/wasm`, and its TypeScript
types are `packages/core/src/wasm.d.ts`; `packages/ts/tests/types.ts` shows what they accept and
refuse.

`packages/core/tests/web.rs` tests that class on real OPFS files, in a headless browser:

```bash
cargo install wasm-pack --locked
wasm-pack test --headless --chrome packages/core --test web
```

`packages/ts/tests/tabs.html` tests the sharing between tabs with several workers on one file:
build the package, serve the repository as above and open
`http://localhost:8765/packages/ts/tests/tabs.html`, whose last line reads "passed".

## Syncing through a server

`db.sync(exchange)` syncs a device with one other copy, such as a server's: it sends the device's
changes through `exchange`, which resolves to that copy's `answerSync(db, request)`, and merges in
the answer. Requests and answers are plain JSON. Both sides compare roots: when they differ, as
after an answer that never arrived, each sends the other every record once more. A record written
on the device while a request is out goes with the next one.

`starlingdb/cloudflare` runs that copy in a Cloudflare Durable Object, one for each user:
`durableFile(ctx.storage)` is a database's file kept in the object's SQLite storage, in pages of
16 KiB, a row each, so a commit writes only the pages it touched.

```js
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile } from "starlingdb/cloudflare";

export class UserDb extends DurableObject {
  db = new Db(durableFile(this.ctx.storage), "server");
  sync(request) {
    return answerSync(this.db, request);
  }
}
```

On a server of your own, `starlingdb/node` keeps that copy in a file on disk, under Node or Bun:
`diskFile(path)` is the file, with a `<path>.lock` beside it while it is open so that no second
process on the machine opens it too. `Db` is ready on import.

```js
import { Db, answerSync, diskFile } from "starlingdb/node";

const db = new Db(diskFile(`/data/${user}.db`), "server"); // once for each user, then kept
const reply = answerSync(db, request); // for each request a device's `db.sync` sends
```

`examples/cloudflare` is a whole Worker, and a script of two devices that sync through it:

```bash
cd examples/cloudflare && bunx wrangler@4 dev
bun examples/cloudflare/devices.ts http://localhost:8787    # in another terminal
```

The Worker in the example trusts the user its path names: a real one takes the user from a session
it has checked. In `packages/ts/tests`, `sync.test.ts` tests the sync and `files.test.ts` the file
on disk; `node.js` runs a server's copy under Node, with processes that race to open one file; and
`cloudflare.js` runs one in a Durable Object, on the Workers runtime that Miniflare runs locally.

In Rust, `db.sync_with(|request| …)` and `db.answer_sync(&request)` are the same sync, by the rules
in `src/sync.rs`. `SyncRequest`, `SyncReply` and `Change` each have a `to_json` and a `from_json`,
the same JSON in Rust and JavaScript, so a server in one answers a device in the other.

## Where things live

Each layer uses only the ones above it. Paths are within `packages/core`.

| File | What it does |
| --- | --- |
| `src/hash.rs`, `src/text.rs` | The hash the tree is built on, and the escaping of the text it hashes |
| `src/mst.rs` | Merkle search tree: get, range, put, remove, diff |
| `src/file.rs` | The one file a store lives in, and the only platform-specific code: a file on disk, an OPFS file, or bytes in memory, each behind the `Storage` trait, which the simulation's disk also implements |
| `src/slots.rs`, `src/slot_format.rs` | The tree's layout in that file: reusable slots, transactions, the kept roots (`SlotStore`) |
| `src/records.rs` | A record's encoding and the merge rule (pure) |
| `src/query.rs` | Filters, ordering and counts (pure) |
| `src/db.rs` | Collections, writes, queries and merging (`Db`) |
| `src/sync.rs` | The rules by which one copy syncs with another it always syncs with, and their JSON |
| `src/typed.rs`, `../derive` | The same operations checked against a Rust record type, a layer over `Db`, and its `#[derive(Collection)]` |
| `src/wasm.rs`, `src/wasm.d.ts` | `Db` as a JavaScript class, in the wasm build only, and its TypeScript types |

The format of the file is described at the top of `slots.rs` and `slot_format.rs`, and a record's
at the top of `records.rs`.

## Not here yet

- Durability of the newest commit. A commit survives the app crashing as soon as `commit`
  returns. It survives the operating system crashing, or the power going, only once the next
  commit or `close` has run: such a crash can drop the last commit, and nothing older. Syncing
  twice a commit would close the gap, at about twice the time for each commit.
- Collecting deletions: a deleted record's ID stays retired and its marker stays in the file.
- Telling the other tabs what a write changed: they share the database, and read it again to see.
- Writing to a damaged file: the simulation damages a file and reads it, but does not go on writing to it.
- Schemas, reactive reads and indexes.
