# Changelog

This file lists each change that an app using StarlingDB can notice. StarlingDB is in alpha, so a
change may need your code to change. Each of those is under "Changed", with what to write
instead.

## Unreleased

### Changed

- **`delete` fails for an ID that no record has ever had,** with the code `"not-found"`. Before, it
  retired the ID. Deleting a record that is already deleted still does nothing.
- **Errors have finer codes.** `insert` on an ID in use fails with `"exists"`. `update` and `delete`
  on an ID never used fail with `"not-found"`. `insert` and `update` on a deleted ID fail with
  `"deleted"`. All three were `"invalid"`.
- **Rust: `Db::diff` gives each record as text,** as `RecordDiff`. It was `Db::diff_changes` and
  `ChangeDiff`. The decoded form is now `Db::diff_decoded` and `DecodedDiff`. `Comparison` is now
  `RecordChange`, and `sync_with` is now `sync`. These names match the TypeScript ones.
- **Rust: `Error` is `#[non_exhaustive]`,** and has the variants `Exists`, `NotFound`, `Deleted`
  and `Version`. A `match` on it needs a `_` arm.
- **Rust: the storage modules are hidden.** `SlotStore`, `Suspended`, `Transaction` and `Text` are
  no longer exported from the crate's root. They stay reachable by their module paths, for the
  crate's own tools, and may change at any time.

### Added

- **Error codes.** Every error from the database has a `code`, of the type `ErrorCode`. Check it
  instead of the message.
- **A version in the sync protocol.** Each request carries `v: 1`. A copy refuses a request of a
  later version than it knows, with the code `"version"`. A request without `v` is version 1, so
  copies from before this change still sync.
- **Rust: `starlingdb::api`,** the API that every language's binding sits on. Its `Database` can be
  shared between threads.
- **Rust: a database that is dropped without `close` still flushes its file.** `close` remains the
  way to learn whether the flush failed.
