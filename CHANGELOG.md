# Changelog

This file lists each change that an app using StarlingDB can notice. StarlingDB is in alpha, so a
change may need your code to change. Each of those is under "Changed" or "Removed", with what to
write instead.

## Unreleased

### Changed

- **`@byearlybird/starling-db/starlingdb_bg.wasm` is now `@byearlybird/starling-db/starling-db_bg.wasm`.**
  If your server or bundler places this file itself, change the import, and serve it as
  `starling-db_bg.wasm`.

## 0.5.0 — 2026-12-28

### Changed

- **`@starlingdb/core` is now `@byearlybird/starling-db`.** Install it in place of the old package, and
  change the imports. The paths after the name, such as `/node`, are the same.
- **The license is now Apache 2.0.** Versions up to 0.4.1 stay under MPL 2.0.

### Removed

- **`@starlingdb/worker` and `@starlingdb/react` moved to [Starling](https://github.com/byearlybird/starling).**
  Its client, `@byearlybird/starling-client`, has them as `/worker` and `/react`, with the same calls. Install it,
  and change the imports.
- **`@starlingdb/cloudflare` has no new versions.** 0.4.1 is the last, and works with
  `@starlingdb/core` 0.4. To run a server's copy, use `@byearlybird/starling-db/node` under Node or
  Bun.
- **`@starlingdb/core/http` is gone, with the error codes `"network"`, `"http"` and `"gone"` and an
  error's `status`.** StarlingDB no longer knows how a sync travels. Give `sync` a function that sends
  each request to the other copy and returns its reply, and answer with `db.answerSync`. The
  [server guide](https://starlingdb.dev/guides/server/) has both halves over HTTP.

### Added

- **The type `Exchange`**, for the function that `sync` takes. It may now return the reply itself, and
  not only a promise of it.

## 0.4.1 — 2026-12-26

### Fixed

- **Every number reads back as it was written.** Before, about one in ten of the numbers with 16 or 17
  digits changed in the last one: `941575.9207622869` was stored as `941575.9207622868`. A sync could
  also fail with `"damaged"` over such a number. Numbers that are stored already stay as they are.
  Update the server before its devices, because a server without this fix refuses some of the numbers
  that a device with it sends.

## 0.4.0 — 2026-12-24

### Changed

- **The file has a new format, and files of earlier versions do not open.** They fail with `"damaged"`.
  Nothing is lost if the records are on a server that you can still sync with: move them there with
  the old version. Everyday writes and reads by ID are faster, and files are smaller.
- **Sync has a new protocol, version 2.** Update the server and its devices together. A copy refuses a
  request of another version with `"version"`. What `Db.root` returns differs from earlier versions
  too. As before, two copies that hold the same records have the same root.
- **A collection's name and a record's ID take at most 200 bytes each.** Longer ones fail with
  `"invalid"`.
- **A query refuses `undefined` in a condition.** It fails with `"invalid"`. Before, the condition was
  left out, so `{ done: false, list: undefined }` matched the records of every list. To leave a
  condition out, leave out its field.
- **The device name is optional.** Leave it out of `open`, `Db`, `createClient`, `createClientInMemory` and
  `SyncedObject`, and the copy writes under a random name, which changes from time to time. You can delete the
  code that made and stored a name. To tell from `stamps` which copy wrote a field, pass a name as before.
  `SyncedObject` no longer names its copy "server" for you, so a subclass needs no constructor.

  ```ts
  const shared = await open("app.starling");
  ```

- **`db.sync(exchange)` is now `sync(db, exchange)`,** a function of `@starlingdb/core`. It takes what `open`
  gives, or a `Db`. Every call of `Db` is now synchronous. To run a sync's steps yourself, use `Db.startSync`
  and `Db.syncStep`.

  ```ts
  import { sync } from "@starlingdb/core";

  await sync(shared, exchange, { onChange });
  ```

- **What `open` gives has two calls: `use` and `close`.** Make every other call inside `use`. It
  waits for the file once, then gives your function the same `Db` as a server has, whose calls return
  results directly. The function must not be async.

  ```ts
  const shared = await open("app.starling");
  const todo = await shared.use((db) => {
    db.update("todos", id, { done: true });
    return db.get("todos", id);
  });
  ```

  The type of `db` is `HeldDb`: `Db` without `close`.

### Removed

- **The command line tool, `@starlingdb/cli`.** To look into a file, open it with `Db`. To merge two
  files, pass one to `sync`.
- **The editor, `@starlingdb/editor`,** and its page on the documentation site.
- **`sizeBytes` and `state`,** with the type `State`. Only the editor used them. For the size, use the length of
  `toBytes`. To tell a deleted record from one that was never here, look for its ID in `deletedIds`.
- **`Db.diff`, `Db.conflicts`, `recordDiff` and `recordFields`,** with the types `Conflict`, `RecordChange`,
  `RecordDiff`, `RecordField` and `Side`. Only the command line tool used them. To see what a sync changed, pass
  `onChange` to `sync`.
- **`countBy`.** Query the records, and count them yourself:

  ```ts
  const byPriority = new Map();
  for (const { values } of db.query("todos", { where: { done: false } })) {
    byPriority.set(values.priority, (byPriority.get(values.priority) ?? 0) + 1);
  }
  ```

- **`deletedCount`.** Use the length of `deletedIds`.
- **`truncate`, from `SyncFile`.** The database never calls it, so a file of your own can leave it out.
- **The `create` option of `diskFile`.** It always creates a missing file. To refuse one, check for it first.
- **The client's `onChange` in `@starlingdb/worker`.** Call `onChange` on each database.
- **`SyncedObject.sync`.** Send the request to `fetch`, or answer it with `this.db.answerSync`.
- **The Rust API.** StarlingDB is for TypeScript for now, and Rust is planned for later. The engine is
  still a Rust crate, but it holds only what the TypeScript packages use.

### Fixed

- **A write is flushed to disk before its call finishes.** Before, a system crash or a power cut could
  take back the last write, even one that a sync had already sent. The device's next write to that
  record then looked like the same write, and a merge could keep the older value. To make many changes,
  put them in one `transaction`, which flushes once for all of them, or twice for a large one.

  A power cut can still take back recent writes where a flush stops short of the drive itself. In a
  browser, the browser decides that.

- **`handleSync` takes a `Db` that has a schema.** Before, the types refused one.
- **A call on a closed `Db` fails with the code `"closed"`.** Before, its error had no code and spoke of a
  null pointer.

## 0.3.0 — 2026-12-23

### Added

- **`open` can keep its file somewhere other than OPFS.** Pass a `FileAdapter` as `adapter`. There are
  two: `opfs()`, the default, and `memory()`, which keeps each file's bytes while the adapter lives.
  With `memory()`, `open` works outside a worker. `memory({ [name]: bytes })` starts with files.

  ```ts
  const adapter = memory();
  const db = await open("app.starling", { device, adapter });
  ```

### Changed

- **The file format changed, and there is no migration.** Opening a file that an earlier version wrote
  fails with `"damaged"`, on devices and servers. To keep its records, read them with 0.2.0 and
  insert them into a new file with this version. Otherwise, delete the file or use a new name.
- **Copies on 0.2.0 and 0.3.0 cannot sync with each other.** The hashes that a sync compares are now
  BLAKE3, not SHA-256. Update every device and server at the same time.
- **Every sync now works the same way.** A sync with a copy that has no records no longer has a path
  of its own, and `after` is gone from `SyncRequest` and `SyncReply`. A large sync
  between copies that both have records needs much less memory. A first sync, where one copy is
  empty, takes more requests, and a first download also more data.
- **`db.sync` tells you what changed as it arrives.** It no longer returns `changed`. Pass `onChange`,
  which is called with the records each answer changed. They are saved by then, so you hear of them
  even if the sync later fails. A large download also needs less memory.

  ```ts
  // Before
  const { changed } = await db.sync(exchange);
  refresh(changed);
  // Now
  await db.sync(exchange, { onChange: (changed) => refresh(changed) });
  ```

- **The worker's `db.onChange` is called during a sync, not only after it.** So a page can show the
  records of a long first download as they arrive, and those of a sync that failed partway.

### Removed

- **`openInMemory`.** Use `open` with `adapter: memory()`. Inside a worker, an `open` without `adapter`
  keeps its file in OPFS.

  ```ts
  // Before
  await openInMemory({ device: "test" });
  await openInMemory({ device: "test", bytes });
  // Now
  await open("test", { device: "test", adapter: memory() });
  await open("test", { device: "test", adapter: memory({ test: bytes }) });
  ```

- **End-to-end encryption.** The `secret` option of core's `open` and `openInMemory` and of a worker's
  opener is gone, with `generateSecret`, `importSecret`, `SealedDb` and the error code `"secret"`.
  There is no replacement for now. A `<name>.sealed` file left by an earlier version is no longer
  read or deleted.
- **`recordText`.** It built a record's text, which only the encryption used. `recordFields` and
  `recordDiff` still read one.
- **The type `DeviceOptions`.** Use `OpenOptions`, which is the same.

## 0.2.0 — 2026-12-07

### Changed

- **A record's values must be JSON.** A `Date`, `Map`, `Set`, `RegExp`, typed array, function,
  `NaN` or `Infinity` in a write fails with `"invalid"`, and the error says where it is. Before,
  `JSON.stringify` turned it into something else without saying so: a `Date` into a string, a
  `Map` into `{}`, `NaN` into `null`. A schema whose records hold such a type no longer compiles.

  ```ts
  // Before
  type Event = { at: Date };
  await db.insert("events", id, { at: new Date() });
  // Now
  type Event = { at: string };
  await db.insert("events", id, { at: new Date().toISOString() });
  ```

- **`transaction` refuses an async function in its types.** It was refused at run time already.
- **Every error that StarlingDB throws has a `code`.** Calls after `close` fail with the new code
  `"closed"`. A bad option or secret fails with `"invalid"`. `open` outside a dedicated worker fails
  with `"invalid"`, and says why.
- **Rust: `Error` has a new variant, `Closed`,** for a call after `close`. Such a call was
  `Error::Invalid`.
- **`diskFile` fails with codes:** `"not-found"` for a missing file with `create: false`, which was
  `"ENOENT"`, and `"busy"` for a file another process has open. The system's error is the `cause`.
- **A sealed database's sync reads the server's key check first,** in its first request, which
  sends no records. A device with another secret fails with the new code `"secret"` and sends nothing. Before,
  it sent records that no other device could read, and every other device's sync then failed. A
  mirror opened with another secret than it was sealed with also fails with `"secret"`. The mirror
  and the server's copy now hold a record `key/check`.
- **A sync request must say its version in `v`.** One without it fails with `"invalid"`, and
  `handleSync` answers it 400. Requests that `sync` makes already hold it.
- **`secret` is only a key from `importSecret`,** not bytes, in core's `open` and `openInMemory`
  and in `@starlingdb/worker`. The secret's bytes then never reach the page's code, the messages to
  the worker, or the worker. Import the key once, keep it (IndexedDB stores it as it is), and open
  with it. Bytes fail with `"invalid"`, and so does a key of another kind.

  ```ts
  // Before
  tasks: () => ({ file: "tasks", secret: bytes }),
  // Now: before creating the client, because openers are synchronous
  const secret = await importSecret(bytes);
  tasks: () => ({ file: "tasks.starling", secret }),
  ```

- **`open` and `openInMemory` take the device name in an options object.** The name is required.
  Your app makes it once for each device, stores it, and passes it on every open.

  ```ts
  // Before
  await open("app.starling", "laptop");
  await openInMemory("laptop", bytes);
  // Now
  await open("app.starling", { device: "laptop" });
  await openInMemory({ device: "laptop", bytes });
  ```

- **`createClient` and `createClientInMemory` need a `device`.** `createClient` no longer makes a
  name and keeps it in `localStorage`.
- **`delete` fails for an ID that no record has ever had,** with the code `"not-found"`. Before, it
  retired the ID. Deleting a record that is already deleted still does nothing.
- **Errors have finer codes.** `insert` on an ID in use fails with `"exists"`. `update` and `delete`
  on an ID never used fail with `"not-found"`. `insert` and `update` on a deleted ID fail with
  `"deleted"`. All three were `"invalid"`.
- **`SyncedObject.close()` is now `destroy()`,** and its `closed` is now `destroyed`. The method
  deletes everything the object holds, which `close` did not say. The storage key is now
  `starling_destroyed`, so an object closed before this change no longer reads as destroyed.
- **`SyncGone` is gone: check the code.** `httpExchange` throws an error with the code `"gone"`
  and `status` 410 when the server no longer has the database.

  ```ts
  // Before
  if (error instanceof SyncGone) showAsGone();
  // Now
  if ((error as DbError).code === "gone") showAsGone();
  ```

- **`@starlingdb/worker` and `@starlingdb/react` give their errors a code,** as core does:
  `"invalid"` for a call they can't make, such as an async query, a `pollMs` of 0 or a missing
  `device`, and `"closed"` for a call on a closed database. Check the code, not the message.
- **`@starlingdb/worker`'s `file` is the whole file name.** The library no longer adds
  `.starling`. Write `file: "tasks.starling"` where you wrote `file: "tasks"`, to keep the same
  file. The sealed mirror is `<file>.sealed`.
- **`handleSync` answers 400 for a bad request,** including one that brings a record that is not
  one. Before, it threw, which most servers turn into a 500. The body holds the reason.
- **`answerSync` fails with `"invalid"` for a request whose record is not one.** It was
  `"damaged"`. From `answerSync`, that code now means only damage in the copy's own file.
- **A sealed database's mirror is the file `<name>.sealed`,** such as `app.starling.sealed`. A
  mirror under another name is not read. The mirror is made again from the app's database, so no
  data is lost. You can delete the old file, which `@starlingdb/worker` named `<file>.sealed`.
- **Rust: `Db::diff` gives each record as text,** as `RecordDiff`. It was `Db::diff_changes` and
  `ChangeDiff`. The decoded form is now `Db::diff_decoded` and `DecodedDiff`. `Comparison` is now
  `RecordChange`, and `sync_with` is now `sync`. These names match the TypeScript ones.
- **Rust: a sync whose answers come later runs with `Db::start_sync` and `Db::sync_step`.**
  `sync_step` returns `None` until the sync is over, then what it did, as `sync` does. It asks
  again on its own when a copy was written to during the sync. `ask_sync`, `finish_sync`,
  `SyncSession` and `SyncStep` are hidden: they make one round, for tests. In `starlingdb::api`,
  `ask_sync` and `finish_sync` are now `start_sync` and `sync_step`, which returns `null` until
  the sync is over.

  ```rust
  // Before: rounds, and "same" or "differ", by hand
  // Now
  let mut syncer = db.start_sync()?;
  let synced = loop {
      let reply = send(syncer.request()).await?;
      if let Some(synced) = db.sync_step(&mut syncer, &reply)? { break synced }
  };
  ```

- **Rust: `Error` is `#[non_exhaustive]`,** and has the variants `Exists`, `NotFound`, `Deleted`
  and `Version`. A `match` on it needs a `_` arm.
- **Rust: the storage modules are hidden.** `SlotStore`, `Suspended`, `Transaction` and `Text` are
  no longer exported from the crate's root. They stay reachable by their module paths, for the
  crate's own tools, and may change at any time.

### Removed

- **`sealed()`.** Pass `secret` to `open` or `openInMemory` instead.

  ```ts
  // Before
  const db = await sealed(
    await open("app.starling", device),
    await open("app.sealed", device),
    secret,
  );
  // Now
  const db = await open("app.starling", { device, secret: await importSecret(bytes) });
  ```

- **The `answerSync(db, request)` function.** Call `db.answerSync(request)` instead.
- **`write([...])`.** Write several records in one `transaction` instead. The command line's
  `write` still takes a list of writes.

  ```ts
  // Before
  await db.write([{ op: "insert", collection: "todos", id, values }]);
  // Now
  await db.transaction((tx) => tx.insert("todos", id, values));
  ```

- **`merge`, `change`, `changes`, `mergeFrom`, `askSync` and `finishSync`.** Merge two copies by
  syncing one with the other, which every `Db` can now do:
  `await a.sync(async (request) => b.answerSync(request))`.
- **`client.remove` in `@starlingdb/worker`.** Open the database and destroy it:
  `client.open("project", id).destroy()`. Opened and destroyed in one go, it never syncs.

### Added

- **Error codes for sync over HTTP.** A server that does not answer with a success gives the code
  `"http"`, and one that answers 410 gives `"gone"`. Both errors hold the HTTP `status`. A request that gets no answer fails with `"network"`, and an answer that is not JSON
  with `"invalid"`.
- **`JsonLike` and `NotAsync`,** the types behind the two rules above.
- **`createClient` takes a `fetch`.** The worker's sync requests are then
  sent from the page, with that `fetch`. Use it for one that works only on the page, such as
  Tauri's HTTP plugin.
- **`sync.pollMs`** syncs again that many milliseconds after each sync, for a server that can't
  have a `live` socket.
- **`httpExchange` takes a function that sends each request,** as its third argument. It is
  `fetch` unless you pass another.
- **`importSecret(bytes)`** imports a secret's 32 bytes as the key that the `secret` option takes.
  Web Crypto never lets the key give its bytes back.
- **Error codes.** Every error from the database has a `code`, of the type `ErrorCode`. Check it
  instead of the message.
- **`Db.sync(exchange)`,** on a server or under Node, as `SharedDb` has it in a browser.
- **`httpExchange` takes a function for its headers,** called before each request. Use it for a
  token that is renewed.
- **A version in the sync protocol.** Each request carries `v: 1`. A copy refuses a request of a
  later version than it knows, with the code `"version"`.
- **`SharedDb.deletedCount`.** It was on `Db` only.
- **More exports from `@starlingdb/core`:** the types `Scalar`, `ScalarField`, `Json`, `Untyped`,
  `Order`, `Conflict`, `RecordDiff`, `RecordChange` and `RecordField`, and the functions
  `recordDiff`, `recordFields` and `recordText`.
- **Rust: `starlingdb::api`,** the API that every language's binding sits on. Its `Database` can be
  shared between threads.
- **Rust: a database that is dropped without `close` still flushes its file.** `close` remains the
  way to learn whether the flush failed.
- **An API reference** on the documentation site.
