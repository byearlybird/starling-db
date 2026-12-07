# Changelog

This file lists each change that an app using StarlingDB can notice. StarlingDB is in alpha, so a
change may need your code to change. Each of those is under "Changed" or "Removed", with what to
write instead.

## Unreleased

### Changed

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
  name and keeps it in `localStorage`. To keep the name a browser already has, read the key
  `starlingdb-device`.
- **`delete` fails for an ID that no record has ever had,** with the code `"not-found"`. Before, it
  retired the ID. Deleting a record that is already deleted still does nothing.
- **Errors have finer codes.** `insert` on an ID in use fails with `"exists"`. `update` and `delete`
  on an ID never used fail with `"not-found"`. `insert` and `update` on a deleted ID fail with
  `"deleted"`. All three were `"invalid"`.
- **`SyncedObject.close()` is now `destroy()`,** and its `closed` is now `destroyed`. The method
  deletes everything the object holds, which `close` did not say. The storage key is now
  `starling_destroyed`, so an object closed before this change no longer reads as destroyed.
- **`SyncGone` is now `SyncGoneError`.** It extends the new `SyncHttpError`, and has `status` 410.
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
  const db = await open("app.starling", { device, secret });
  ```

- **The `answerSync(db, request)` function.** Call `db.answerSync(request)` instead.

### Added

- **Error codes.** Every error from the database has a `code`, of the type `ErrorCode`. Check it
  instead of the message.
- **`SyncHttpError`.** `httpExchange` throws it when the server does not answer with a success. Its
  `status` holds the HTTP status.
- **`httpExchange` takes a function for its headers,** called before each request. Use it for a
  token that is renewed.
- **A version in the sync protocol.** Each request carries `v: 1`. A copy refuses a request of a
  later version than it knows, with the code `"version"`. A request without `v` is version 1, so
  copies from before this change still sync.
- **`SharedDb.deletedCount`.** It was on `Db` only.
- **More exports from `@starlingdb/core`:** the types `Scalar`, `ScalarField`, `Json`, `Untyped`,
  `Order`, `Conflict`, `Merged`, `RecordDiff`, `RecordChange` and `RecordField`, and the functions
  `recordDiff`, `recordFields` and `recordText`.
- **Rust: `starlingdb::api`,** the API that every language's binding sits on. Its `Database` can be
  shared between threads.
- **Rust: a database that is dropped without `close` still flushes its file.** `close` remains the
  way to learn whether the flush failed.
- **An API reference** on the documentation site.
