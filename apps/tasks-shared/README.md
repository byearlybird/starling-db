# Tasks, in shared projects

Projects that several people read and change together, each on any number of devices. Every
device keeps a database for each project it's in, and syncs it with the server's copy. The server
decides who's in each project.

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
**Add a device** on the list of projects puts your own projects on your phone.

## The databases

| Database | One for      | Holds                                                       | Written by                                           |
| -------- | ------------ | ----------------------------------------------------------- | ---------------------------------------------------- |
| Home     | each person  | `projects`: the projects they're in. `profile`: their name. | `projects` by the server, `profile` by their devices |
| Project  | each project | `info`: its name. `tasks`.                                  | its members' devices                                 |

Each is a file on each device and a Durable Object on the server (`Home` and `Project` in
`server/index.ts`), synced the way the `tasks` app's one database is.

**The member list isn't in a database.** It's in the project object's own storage, beside its
database. A member could change anything they sync, so the server keeps the list where syncing
can't reach it, and checks it on every sync and every socket.

## Joining and leaving

1. **Invite:** any member asks the server for an invite code. The link carries it after `#`.
2. **Join:** whoever opens the link sends the code back. The server adds them to the member list,
   then writes `{ member: true }` for the project into their home database.
3. **Their devices** sync the home database, see the project, open a file for it and sync it
   (`useProjects` in `src/client.ts`).
4. **Remove:** the owner removes a member, or a member leaves. The server takes them off the list,
   closes their sockets, refuses their syncs, and writes `{ member: false }` into their home
   database. Their devices close the project and delete its file.

What a removed member had already synced stays wherever they copied it: no server can take it
back from a device. A home record is marked `member: false` rather than deleted, because a
deleted record's ID can't be used again, and they might be invited back.

## Good to know

- **People** are random keys, as accounts are in the `tasks` app. Other members see a hash of your
  key and the name you gave, never the key.
- **Deleting a task deletes it for everyone, for good:** a deletion beats every write, from any
  device. The app asks first.
- **Two people change the same task:** both changes are kept if they are to different fields.
  For the same field, one person's value is kept.
- **Offline:** tasks can be read, added and changed offline. Making, joining and leaving projects,
  and the member list, need the server.
- **The owner** can't leave: a real app would hand ownership on, or delete the project.

## Next

[`tasks-shared-encrypted`](../tasks-shared-encrypted) shares projects with the server unable to read
them.
