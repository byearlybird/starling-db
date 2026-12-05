# Tasks, end-to-end encrypted

[`tasks`](../tasks), with the tasks sealed on each device before they reach the
server. Whoever runs the server can't read them, or even their IDs. Tap **Show what the server sees**
in the app to see what it holds.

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

Browsers only give a page its own files (OPFS) and WebCrypto on `https://` or `localhost`, so a
phone can't use `http://<your-laptop>:5173`. Either:

- **Tunnel** the dev server to a temporary `https://` address, with no account:
  `pnpm dlx cloudflared tunnel --url http://localhost:5173`
- **Deploy** it to your Cloudflare account, at a `*.workers.dev` address: `pnpm run deploy`

Open the app on your laptop, tap **Add a device**, and scan the code with your phone.

## What changed from `tasks`

| File              | Change                                                                                                                                                                                                                                                          |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/secret.ts`   | Was `account.ts`. There is no account key: each device has the same 32-byte secret, from `generateSecret()`. A second device gets it from the link.                                                                                                             |
| `src/client.ts`   | The client, whose opener gives the database its `secret`, so the library seals it (with `sealed`, in a second file) before it syncs. The server knows it by an access key derived from the secret. `src/db.ts` and `src/db.worker.ts` are the same as `tasks`'. |
| `server/index.ts` | The same server, renamed `Relay`, plus `/api/records` for "What the server sees".                                                                                                                                                                               |

- **The secret never reaches the server.** The link carries it after `#`, which browsers don't
  send to servers.
- **The server still needs a key to let a device in.** Each device derives an _access key_ from
  the secret with HKDF and sends that. It names the relay, so a stranger can't write to it, and
  the secret can't be worked out from it.
- **What the server still sees:** how many records there are, which are deleted, how many fields
  each has and their sizes, each field's stamp (a write count and the random name of the device
  that set it), and when they change. The main README's "Syncing end-to-end encrypted" has the details.
- **Losing the secret:** it's in each device's `localStorage`. If every device loses it, the tasks
  can't be opened again: the server can't help. A real app would also offer it as a recovery
  phrase to write down.

## Where the secret lives

It's in `localStorage`, as plain text, which is fine for a demo but not for a real app:

- **A script running on the page** can read it and send it away, and then has the tasks for
  good. That's any XSS bug, or a compromised dependency. Keeping the secret anywhere the page can
  read it has the same problem.
- **Anyone who can read the browser's profile on disk** can read it too.
- **Other sites can't:** storage is per origin.

Why not a non-extractable `CryptoKey` in IndexedDB? It can be used but never read, so a script
couldn't steal it; but then the app couldn't make the **Add a device** link either, which needs
the secret itself. Wrapping the secret under such a key doesn't help: the page must unwrap it to
share it, and so can a script.

What a real app would do instead:

- **Wrap the secret with a passphrase** (PBKDF2 or Argon2, then AES-KW), store only the wrapped
  bytes, and ask for the passphrase once a session. A stolen disk is then no use.
- **Or wrap it with a passkey,** through WebAuthn's
  [PRF extension](https://w3c.github.io/webauthn/#prf-extension), so unlocking is a fingerprint.
- **And keep scripts off the page that shouldn't be there:** a strict Content Security Policy,
  and few dependencies. Nothing protects a secret from code that runs as the app.

## Next

[`tasks-shared`](../tasks-shared) shares projects between people, with the server deciding
who's in each one.
