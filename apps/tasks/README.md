# Tasks, synced between your devices

This is a to-do list that works offline. It syncs between your phone and laptop through a small
server. Every device keeps the whole list in its own database in the browser. It syncs that
database with the server's copy whenever either one changes.

## Run it

First, build the database packages once, from the repository's root (see the main README):

```bash
pnpm install
pnpm --filter @starlingdb/core build
pnpm --filter @starlingdb/cloudflare build
pnpm --filter @starlingdb/worker build
pnpm --filter @starlingdb/react build
```

Then, in this folder:

```bash
pnpm dev          # http://localhost:5173
```

### On your phone too

Browsers give a page its own files (OPFS) only on `https://` or `localhost`. So a phone can't use
`http://<your-laptop>:5173`. Instead, do one of these:

- **Tunnel** the dev server to a temporary `https://` address, with no account:
  `pnpm dlx cloudflared tunnel --url http://localhost:5173`
- **Deploy** it to your Cloudflare account, at a `*.workers.dev` address: `pnpm run deploy`

Open the app on your laptop, tap **Add a device**, and scan the code with your phone.

## How it works

| File               | What it does                                                                                                                                                                                                                                                                                                                        |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `server/index.ts`  | The server. It runs one Durable Object per account, which holds that account's copy of the tasks. Devices sync with that copy through `SyncedObject`. When one device changes the copy, the server tells every other device through its open WebSocket.                                                                             |
| `src/db.ts`        | The tasks database. It has the schema, and a query or a mutator for each thing the page does with the database. Each mutator is one transaction. Both the page and the worker import this file.                                                                                                                                     |
| `src/db.worker.ts` | The worker the database runs in. It is one line, `serve(databases)`. The database must run in a worker, because only a worker can open the page's OPFS file.                                                                                                                                                                        |
| `src/client.ts`    | The page's side. It creates the client with [`@starlingdb/worker`](../../packages/worker), which says how the database is opened: its file, and how it syncs. It also makes the hooks from the client with [`@starlingdb/react`](../../packages/react). The library syncs after each write, and whenever the server says "changed". |
| `src/account.ts`   | The account, which is a random key. A second device joins by opening a link that carries the key.                                                                                                                                                                                                                                   |
| `src/main.tsx`     | Renders the app.                                                                                                                                                                                                                                                                                                                    |
| `src/App.tsx`      | The page, in React. It uses `useQuery`, `useDatabase` and `useSyncStatus`, and is built from the shared [`@starlingdb/mono`](../../packages/mono) components.                                                                                                                                                                       |

- **Accounts:** an account is a random 128-bit key. The device sends it to the server with each
  sync. There's no sign-up or password. Whoever has the key has the account, so treat the link like
  a password. The key travels after `#` in the link, and browsers don't send that part to servers.
- **Offline:** writes go to the device's database first, so the app works offline. When the socket
  reconnects, the device syncs the changes it missed and the changes it made in the meantime.
- **Two devices change the same task:** if they change different fields, such as the title and
  whether it's done, both changes are kept. If they change the same field, one device's value is
  kept (see "Syncing through a server" in the main README).
- **Device names:** each browser names itself with a random ID. The ID is stored in `localStorage`
  and shared by the browser's tabs, because the tabs share one database file.

## Next

[`tasks-encrypted`](../tasks-encrypted) is the same app, with the tasks encrypted so the server
can't read them.
