# Tasks, in shared projects, end-to-end encrypted

This is the [`tasks-shared`](../tasks-shared) app, but the server can't read anything. It can't
read the tasks, the project names, or who's in a project. Every database syncs through the same kind
of relay as in [`tasks-encrypted`](../tasks-encrypted). The people who share a project share its
secret.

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

### On your phone too, and with other people

Browsers give a page its own files (OPFS) and WebCrypto only on `https://` or `localhost`. So a
phone can't use `http://<your-laptop>:5173`. Instead, do one of these:

- **Tunnel** the dev server to a temporary `https://` address, with no account:
  `pnpm dlx cloudflared tunnel --url http://localhost:5173`
- **Deploy** it to your Cloudflare account, at a `*.workers.dev` address: `pnpm run deploy`

To invite someone, make a project, tap **Show members**, then tap **Invite someone**. Send them the
link. To put all your projects on your phone, tap **Add a device** on the list of projects.

## Secrets all the way down

| Database                 | Sealed with          | Holds                                                     |
| ------------------------ | -------------------- | --------------------------------------------------------- |
| Home, one per person     | the person's secret  | `projects`: each project's secret. `profile`: their name. |
| Project, one per project | the project's secret | `info`: its name. `tasks`. `members`: who joined.         |

Each database is opened with its `secret`, so it syncs sealed. It syncs with a relay named by an
_access key_, which HKDF derives from the database's secret (`src/client.ts`). The server has only
one kind of relay (`server/index.ts`), so it can't tell a home from a project.

- **Your devices:** the **Add a device** link carries your secret. A device with your secret opens
  your home. Your home holds every project's secret, so the device opens your projects too.
- **Making a project** writes a new secret into your home. It doesn't ask the server, so it works
  offline.
- **Inviting** means giving someone the project's secret. The link carries it after `#`, and
  browsers don't send that part to servers. Anyone with the link can join, any number of times.
- **Joining** writes the secret into the joiner's home, so all their devices follow. It also adds
  their name to the project's `members`.

## Removing someone

The server has no member list, so it can't shut anyone out. Instead, removing someone moves the
project to a new secret (`removeMembers` in `src/client.ts`):

1. Make a new secret. Copy the project's name, tasks and members (except the person removed) into a
   new project sealed with that secret.
2. Close the old relay. It deletes what it holds and refuses every sync from then on.
3. Swap the old project for the new one in your home. Your other devices follow.
4. Send the new link to everyone who stays. Until they open it, they see that the project was
   moved.

As in any shared app, the removed person keeps what they had already synced. They get nothing
written after that.

## Good to know

- **Anyone with a project's secret is a full member.** They can change any task, remove others, or
  close the relay. The server can't check, because it can't read anything. A sturdier design gives
  each person a key pair, and seals each project's secret to each member's public key. It also
  needs a way to check those keys. Signal and MLS work this way, and it is far more than this
  example does.
- **`members` lists what each person said when they joined.** It is not proof of who's in.
- **What the server still sees:** how many databases and records there are, how many fields each
  record has, the fields' sizes and stamps, and when they change. See `tasks-encrypted`'s README.
- **Your secret is in `localStorage`,** as in `tasks-encrypted`. That app's README section "Where
  the secret lives" says what this exposes and what a real app would do. Here it matters more. Your
  home holds every project's secret, so whoever reads your secret can open all of your projects.
- **Losing your secret** loses your home, and with it every project. The only way back into a
  project is for someone to send you its link again.
- **Deleting a task deletes it for everyone, for good,** as in `tasks-shared`. The app asks before
  it deletes.
