---
title: Quickstart
description: Add StarlingDB to a web app. Open a database, write and read records, and sync two copies.
---

By the end of this page, you will have a StarlingDB database in a web app, with records you wrote
and read, synced with a second copy.

## Before you start

- A web app built with a bundler that supports web workers, such as Vite.
- If you use Vite, set it to build workers as ES modules. Without this, the production build fails:

```ts title="vite.config.ts"
import { defineConfig } from "vite";

export default defineConfig({
  worker: { format: "es" },
});
```

## 1. Install the package

```bash
npm install @byearlybird/starling-db
```

## 2. Start a worker

Browsers only give StarlingDB the file access it needs inside a dedicated worker. Start one from
your page:

```ts snippet="page#worker" title="main.ts"

```

## 3. Open a database

Put the rest of the code on this page in the worker.

```ts snippet="quickstart#open" title="db-worker.ts"

```

This keeps the database in the browser's storage for your site.

The type in angle brackets is your schema. TypeScript uses it to check your collection names,
records and queries.

## 4. Write records

A record is a JSON object with an ID that you choose. It belongs to a named collection, which you
don't need to create first. Use a random ID for most records.

```ts snippet="quickstart#write"

```

Calls on `db` return their results directly, not promises. Once a call returns, its change is saved.

## 5. Read records

Read one record by its ID with `get`. Find records with `query`.

```ts snippet="quickstart#read"

```

The loop prints the ID and title of the one to-do that isn't done, `Ship the release`.

## 6. Sync two copies

A sync leaves two copies with the same records. Here `openMemory` gives a second copy, which is not kept in a file. In your
app, it would be on another device or a server.

```ts snippet="quickstart#merge"

```

The last line prints `true`. It would be `false` if either copy was written to during the sync.

## Before you ship: more than one tab

One tab at a time can have the database open. In a second tab of your app, `open` fails with a
`"busy"` error after a second. Either tell the user that the app is open in another tab, or use the
client of [Starling](https://github.com/byearlybird/starling), which shares one database between tabs.

## Next steps

- [Read and write records](/typescript/records/) covers filtering, sorting and transactions.
- [Sync through a server](/guides/server/) keeps a user's devices in sync.
- [Starling](https://github.com/byearlybird/starling) is a ready-made server for web apps. Its client adds a
  worker, React hooks, sign-in and encryption.
