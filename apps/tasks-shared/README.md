# Tasks, in shared projects

This app holds projects that several people read and change together. Each person can use any
number of devices. Every device keeps a database for each project it's in, and syncs that database
with the server's copy. The server decides who's in each project.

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
link. To put your own projects on your phone, tap **Add a device** on the list of projects.

## The databases

| Database | One for      | Holds                                                       | Written by                                           |
| -------- | ------------ | ----------------------------------------------------------- | ---------------------------------------------------- |
| Home     | each person  | `projects`: the projects they're in. `profile`: their name. | `projects` by the server, `profile` by their devices |
| Project  | each project | `info`: its name. `tasks`.                                  | its members' devices                                 |

Each database is a file on each device and a Durable Object on the server (`Home` and `Project` in
`server/index.ts`). Each syncs the same way as the one database in the `tasks` app.

**The member list isn't in a database.** It's in the project object's own storage, beside its
database. A member could change anything they sync. So the server keeps the list where syncing
can't reach it, and checks it on every sync and every socket.

## Joining and leaving

1. **Invite:** any member asks the server for an invite code. The link carries the code after `#`.
2. **Join:** the person who opens the link sends the code back. The server adds them to the member
   list. It then writes `{ member: true }` for the project into their home database.
3. **Their devices** sync the home database and see the project. They open a file for the project
   and sync it (`useProjects` in `src/client.ts`).
4. **Remove:** the owner removes a member, or a member leaves. The server then:
   - takes them off the list
   - closes their sockets
   - refuses their syncs
   - writes `{ member: false }` into their home database

   Their devices then close the project and delete its file.

A removed member keeps whatever they had already synced, wherever they copied it. No server can
take data back from a device. The server marks the home record `member: false` instead of deleting
it. That is because a deleted record's ID can't be used again, and the person might be invited back.

## Good to know

- **People** are random keys, like accounts in the `tasks` app. Other members see a hash of your
  key and the name you gave, never the key itself.
- **Deleting a task deletes it for everyone, for good.** A deletion beats every write, from any
  device. The app asks before it deletes.
- **Two people change the same task:** if they change different fields, both changes are kept. If
  they change the same field, one person's value is kept.
- **Offline:** you can read, add and change tasks offline. Making, joining and leaving projects
  needs the server, and so does the member list.
- **The owner** can't leave. A real app would let the owner pass ownership on, or delete the
  project.

## Next

[`tasks-shared-encrypted`](../tasks-shared-encrypted) shares projects in a way the server can't
read.
