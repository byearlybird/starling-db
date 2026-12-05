# Tasks, in shared projects, end-to-end encrypted

[`tasks-shared`](../tasks-shared) with the server unable to read anything: not the tasks, not
the project names, not who's in a project. It's [`tasks-encrypted`](../tasks-encrypted)'s relay for
every database, and the people who share a project share its secret.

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

### On your phone too, and with other people

Browsers only give a page its own files (OPFS) and WebCrypto on `https://` or `localhost`, so a
phone can't use `http://<your-laptop>:5173`. Either:

- **Tunnel** the dev server to a temporary `https://` address, with no account:
  `pnpm dlx cloudflared tunnel --url http://localhost:5173`
- **Deploy** it to your Cloudflare account, at a `*.workers.dev` address: `pnpm run deploy`

Make a project, tap **Show members**, tap **Invite someone**, and send the link to someone else.
**Add a device** on the list of projects puts all your projects on your phone.

## Secrets all the way down

| Database                 | Sealed with          | Holds                                                     |
| ------------------------ | -------------------- | --------------------------------------------------------- |
| Home, one per person     | the person's secret  | `projects`: each project's secret. `profile`: their name. |
| Project, one per project | the project's secret | `info`: its name. `tasks`. `members`: who joined.         |

Each is opened with `sealed(app, mirror, secret)` and synced with a relay named by an _access
key_ that HKDF derives from its secret (`src/client.ts`). The server is one kind of relay
(`server/index.ts`), and it can't tell a home from a project.

- **Your devices:** the **Add a device** link carries your secret. A device with it opens
  your home, which holds every project's secret, so it opens your projects too.
- **Making a project** is a new secret written into your home. No server is asked, so it works
  offline.
- **Inviting** is giving the project's secret: the link carries it after `#`, which browsers don't
  send to servers. Anyone with the link can join, as many times as it's opened.
- **Joining** writes the secret into the joiner's home, so all their devices follow, and adds
  their name to the project's `members`.

## Removing someone

The server has no member list, so it can't shut anyone out. Removing someone moves the project
instead (`removeMembers` in `src/client.ts`):

1. Make a new secret, and copy the project's name, tasks and members (all but the one removed)
   into a new project sealed with it.
2. Close the old relay: it deletes what it holds and refuses every sync from now on.
3. Swap the projects in your home. Your other devices follow.
4. Send the new link to everyone who stays. Until they open it, they see that the project was
   moved.

The removed person keeps what they had synced, as in any shared app. They get none of what's
written after.

## Good to know

- **Anyone with a project's secret is a full member.** They can change any task, remove others,
  or close the relay. The server can't check, because it can't read anything. A sturdier design
  gives each person a key pair and seals each project's secret to each member's public key, with
  a way to check those keys. That's how Signal and MLS work, and much more than this example.
- **`members` is what each person said when they joined**, not proof of who's in.
- **What the server still sees:** how many databases and records there are, how many fields each
  record has, the fields' sizes and stamps, and when they change. See `tasks-encrypted`'s README.
- **Your secret is in `localStorage`,** as in `tasks-encrypted`, whose README's "Where the secret
  lives" says what that exposes and what a real app would do. Here it matters more: your home
  holds every project's secret, so whoever reads yours can open all of your projects.
- **Losing your secret** loses your home, and so every project, unless someone sends you the
  project's link again.
- **Deleting a task deletes it for everyone, for good,** as in `tasks-shared`. The app asks first.
