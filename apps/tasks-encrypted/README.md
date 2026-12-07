# Tasks, end-to-end encrypted

This is the [`tasks`](../tasks) app, with each device sealing (encrypting) the tasks before they
reach the server. Whoever runs the server can't read the tasks, or even their IDs. To see what the
server holds, tap **Show what the server sees** in the app.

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

Browsers give a page its own files (OPFS) and WebCrypto only on `https://` or `localhost`. So a
phone can't use `http://<your-laptop>:5173`. Instead, do one of these:

- **Tunnel** the dev server to a temporary `https://` address, with no account:
  `pnpm dlx cloudflared tunnel --url http://localhost:5173`
- **Deploy** it to your Cloudflare account, at a `*.workers.dev` address: `pnpm run deploy`

Open the app on your laptop, tap **Add a device**, and scan the code with your phone.

## What changed from `tasks`

| File              | Change                                                                                                                                                                                                                                                                                                                   |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `src/secret.ts`   | Was `account.ts`. There is no account key. Instead, every device has the same 32-byte secret, from `generateSecret()`. A second device gets the secret from the link.                                                                                                                                                    |
| `src/client.ts`   | The client. Its opener gives the database its `secret`, so the library seals the records before they sync (the `secret` option, which keeps the sealed records in a second file). The server knows the database by an access key derived from the secret. `src/db.ts` and `src/db.worker.ts` are the same as in `tasks`. |
| `server/index.ts` | The same server, renamed `Relay`, plus `/api/records` for "What the server sees".                                                                                                                                                                                                                                        |

- **The secret never reaches the server.** The link carries it after `#`, and browsers don't send
  that part to servers.
- **The server still needs a key to let a device in.** Each device derives an _access key_ from
  the secret with HKDF, and sends that. The access key names the relay, so a stranger can't write
  to it. No one can work out the secret from the access key.
- **What the server still sees:**
  - how many records there are, and which are deleted
  - how many fields each record has, and their sizes
  - each field's stamp: a write count, and the random name of the device that set it
  - when these change

  The main README's "Syncing end-to-end encrypted" has the details.

- **Losing the secret:** the secret is in each device's `localStorage`. If every device loses it,
  no one can open the tasks again, and the server can't help. A real app would also offer the
  secret as a recovery phrase to write down.

## Where the secret lives

The secret is in `localStorage`, as plain text. That is fine for a demo, but not for a real app:

- **A script running on the page** can read the secret and send it away. It then has the tasks for
  good. Any XSS bug or compromised dependency can do this. The same is true wherever the page can
  read the secret.
- **Anyone who can read the browser's profile on disk** can read the secret too.
- **Other sites can't read it,** because storage is per origin.

Why not use a non-extractable `CryptoKey` in IndexedDB? The page can use such a key but never read
it, so a script couldn't steal it. But then the app couldn't make the **Add a device** link either,
because the link needs the secret itself. Wrapping (encrypting) the secret under such a key doesn't
help. The page must unwrap the secret to share it, and so can a script.

What a real app would do instead:

- **Wrap the secret with a passphrase** (PBKDF2 or Argon2, then AES-KW). Store only the wrapped
  bytes, and ask for the passphrase once per session. A stolen disk is then of no use.
- **Or wrap it with a passkey,** through WebAuthn's
  [PRF extension](https://w3c.github.io/webauthn/#prf-extension), so unlocking takes a fingerprint.
- **And keep unwanted scripts off the page,** with a strict Content Security Policy and few
  dependencies. Nothing protects a secret from code that runs as the app.

## Next

[`tasks-shared`](../tasks-shared) shares projects between people. The server decides who's in each
project.
