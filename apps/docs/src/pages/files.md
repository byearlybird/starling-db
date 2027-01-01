---
title: Files
description: Where a StarlingDB database is stored, when a write is safe, and how to copy and check it.
---

A StarlingDB database is one file. Your app reads and writes the file directly, with no database
server in between.

## Open a database

Import `open` for the place where your app runs:

| Import                          | Opens                                                              | Where it works               |
| ------------------------------- | ------------------------------------------------------------------ | ---------------------------- |
| `@byearlybird/starling-db/web`  | `await open(name)`: a file in the browser's own storage            | A browser's dedicated worker |
| `@byearlybird/starling-db/node` | `open(path)`: a file on disk, in a directory that exists           | Node and Bun                 |
| `@byearlybird/starling-db`      | `await openMemory()`: no file, so it is lost when the program ends | Anywhere                     |

All three give you the same `Db`, whose calls return their results directly.

Under Node and Bun, `openFile(file)` from `@byearlybird/starling-db/node` opens a database in a file
of your own: any object with the five methods of `SyncFile`, such as one that keeps its bytes in
another store. Nothing locks such a file, so make sure that only one `db` has it.

```ts snippet="sync#opens"

```

## One at a time

A file is open in one place at a time. Until you call `close`, anyone else who opens it gets a
`"busy"` error: another tab, another process, or another part of your own program. So open each file
once, and use that `db` everywhere.

In a web app, this means that only one tab can use the database. The client of
[Starling](https://github.com/byearlybird/starling) shares one database between tabs.

To delete a database in a browser, close it and call `remove(name)`, from `@byearlybird/starling-db/web`. While it is open anywhere, `remove` fails with `"busy"`.
`list()` gives the names of the files there.

## When a write is safe

Each call that writes, such as `insert` or `transaction`, saves all of its changes or none of them.
Once the call finishes, the write is saved, and a crash of your app doesn't undo it.

StarlingDB also asks the system to flush each write to disk before the call finishes. In a browser,
the browser decides how far that flush goes, so a power failure might still undo the most recent
writes.

## Keep a browser from clearing it

A browser can clear a site's storage when the device runs low on space. Ask it to keep yours:

```ts
await navigator.storage.persist(); // resolves to true if the browser agreed
```

## Copy a database

To export or back up data, get the whole database as bytes. You can open a database in memory from
those bytes.

```ts snippet="sync#bytes"

```

> [!CAUTION]
> After you restore a database from a backup, sync it before you write to it. Otherwise a merge may
> keep an older edit instead of your new one.

## Check a file for damage

StarlingDB checks each part of the file for damage each time it reads it. To check the whole file
at once, call `verify`.

```ts snippet="sync#verify"

```

## The file format can change

StarlingDB is in alpha. A new version might not read a file that an older version wrote, and there
is no tool to convert files yet.
