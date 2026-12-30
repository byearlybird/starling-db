---
title: Sync through a server
description: Keep a copy of each user's database on your own server, under Node or Bun, and sync every device with it.
---

This guide keeps a user's devices in sync by giving your server one more copy of the user's
database. Each device syncs with that copy. The server has no merge logic of its own: it answers
each request and forgets it.

You need a database open on the device, as in the [quickstart](/typescript/quickstart/). The
server's copy is a file on disk, under Node or Bun.

If you'd rather not write a server, [Starling](https://github.com/byearlybird/starling) is a ready-made
one, with user accounts.

## 1. Sync from the device

StarlingDB doesn't know how a sync travels. You give `sync` a function that sends each request to
your server and returns the reply. Both are plain JSON. This one uses `fetch`:

```ts snippet="server#device"

```

`onChange` hears which records the sync changed on the device. Read those again to update what the
user sees. Good times to sync are when the app starts, after each write, and when the device comes
back online.

An error your function throws ends the sync, and `sync` rejects with it. Nothing needs repair: sync
again later.

## 2. Run the server's copy

Pass each request to `answerSync` and send back what it returns. Open one copy for
each user and keep it open:

```ts snippet="server#server"

```

`answerSync` throws an error with the code `"invalid"` or `"version"` when the request is at fault, so
a real server answers those with a 400.

Then serve `handle`. With Bun:

```ts snippet="server#bun"

```

Node's own server doesn't use `Request` and `Response`, so there you need a small adapter or a
framework that does.

Close every copy when the server stops. This frees each file for the next process that opens it.

```ts snippet="server#shutdown"

```

Open each user's file in one process only, so requests for the same user must reach the same
server.
