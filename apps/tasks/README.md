# Tasks, synced between your devices

A to-do list that works offline and syncs between your phone and laptop through a small server.
Every device keeps the whole list in its own database, in the browser, and syncs it with the
server's copy whenever either changes.

## Run it

Build the database packages once, from the repository's root (see the main README):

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

Browsers only give a page its own files (OPFS) on `https://` or `localhost`, so a phone can't use
`http://<your-laptop>:5173`. Either:

- **Tunnel** the dev server to a temporary `https://` address, with no account:
  `pnpm dlx cloudflared tunnel --url http://localhost:5173`
- **Deploy** it to your Cloudflare account, at a `*.workers.dev` address: `pnpm run deploy`

Open the app on your laptop, tap **Add a device**, and scan the code with your phone.

## How it works

| File               | What it does                                                                                                                                                                                                                                                                                                  |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `server/index.ts`  | The server: one Durable Object per account, holding that account's copy of the tasks, which `answerSync` syncs with. It tells each device's open WebSocket when another device changed it.                                                                                                                    |
| `src/db.ts`        | The tasks database, as a class: its schema, and a method for each thing the page does with it, each one transaction. Both the page and the worker import it.                                                                                                                                                  |
| `src/db.worker.ts` | One line, `serve(databases)`: the worker the database runs in (only there can a page open its OPFS file).                                                                                                                                                                                                     |
| `src/client.ts`    | The page's side: the client, from [`@starlingdb/worker`](../../packages/worker), which says how the database is opened (its file, and how it syncs), and the hooks made from it with [`@starlingdb/react`](../../packages/react). The library syncs after each write, and whenever the server says "changed". |
| `src/account.ts`   | The account: a random key. A second device joins by opening a link that carries it.                                                                                                                                                                                                                           |
| `src/main.tsx`     | Renders the app.                                                                                                                                                                                                                                                                                              |
| `src/App.tsx`      | The page, in React: `useDatabase`, `useQuery` and `useSyncStatus`, from the shared [`@starlingdb/mono`](../../packages/mono) components.                                                                                                                                                                      |

- **Accounts:** an account is a random 128-bit key, sent to the server with each sync. There's no
  sign-up or password: whoever has the key has the account, so treat the link like a password.
  The key travels after `#` in the link, which browsers don't send to servers.
- **Offline:** writes go to the device's database first, so the app works offline. When the
  socket reconnects, the device syncs what it missed and what it wrote meanwhile.
- **Two devices change the same task:** both changes are kept if they are to different fields,
  such as its title and whether it's done. For the same field, one device's value is kept
  (see "Syncing through a server" in the main README).
- **Device names:** each browser names itself with a random ID, stored in `localStorage` and
  shared by its tabs, as they share one database file.

## Next

[`tasks-encrypted`](../tasks-encrypted) is the same app, with the tasks encrypted so that the server
can't read them.
