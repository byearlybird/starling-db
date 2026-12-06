import { useEffect } from "react";
import { createHooks } from "@starlingdb/react";
import { createClient, type Handle, type OpenOptions } from "@starlingdb/worker";
import { base64url, unbase64url } from "./base64";
import { databases, type Home, type Project } from "./db";
import { personSecret } from "./secret";

export type HomeDb = Handle<typeof Home>;
type ProjectDb = Handle<typeof Project>;

export const secret = personSecret();
const mySecret = unbase64url(secret);
// Awaited here, because the client's openers must be synchronous.
const homeKey = await accessKey(mySecret);
// Derived for a different purpose than the home's access key. The other members all see this ID
// in `members`, so it must not let them sync this person's home.
export const me = await derive(mySecret, "tasks member id");

function sealedAt(key: string, secret: Uint8Array): OpenOptions {
  return {
    file: key,
    secret,
    sync: {
      url: "/api/sync",
      live: `/api/live?key=${key}`,
      headers: { Authorization: `Bearer ${key}` },
    },
  };
}

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    home: () => sealedAt(homeKey, mySecret),
    project: ({ id, secret }: { id: string; secret: string }) => sealedAt(id, unbase64url(secret)),
  },
});

export const { useDatabase, useDatabases, useQuery, useSyncStatus } = createHooks(client);

export function useProjects(home: HomeDb | undefined) {
  const memberships = useQuery(home, (home) => home.memberships());
  const projects = (member: boolean) =>
    memberships
      ?.filter(({ values }) => values.member === member)
      .map(({ id, values }) => ({ id, secret: values.secret })) ?? [];
  const joined = projects(true);
  const left = projects(false);
  const dbs = useDatabases("project", joined);

  // Remove every left project, each time. This also catches a project left on another device.
  // Removing a project that's already gone does nothing.
  useEffect(() => {
    for (const project of left) void client.remove("project", project);
  }, [left.map(({ id }) => id).join()]);

  return (
    memberships && {
      open: joined.map((project, i) => ({ ...project, db: dbs[i] })),
      left: left.map(({ id }) => id),
    }
  );
}

export async function createProject(home: HomeDb, name: string) {
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const id = await addProject(home, secret);
  await withProject({ id, secret: base64url(secret) }, async (db) => {
    await db.create(name);
    await introduce(db, home);
  });
  return id;
}

export async function joinProject(home: HomeDb, projectSecret: string) {
  const secret = unbase64url(projectSecret);
  const id = await addProject(home, secret);
  await withProject({ id, secret: projectSecret }, async (db) => {
    await db.sync(); // Get its name and tasks before showing it.
    await introduce(db, home);
  });
  return id;
}

export function inviteLink(secret: string) {
  return `${location.origin}/#join=${secret}`;
}

export async function leaveProject(home: HomeDb, id: string, db: ProjectDb) {
  await db.leave(me);
  await db.sync().catch(() => {}); // Tell the others, if online.
  await home.leaveProject(id);
}

/** See "Removing someone" in the README. */
export async function removeMembers(home: HomeDb, id: string, db: ProjectDb, removed: string[]) {
  const everything = await db.everything();
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const fresh = await addProject(home, secret);
  await withProject({ id: fresh, secret: base64url(secret) }, (db) =>
    db.copyFrom(everything, removed),
  );

  // A project's ID is its access key.
  await fetch("/api/close", { method: "POST", headers: { Authorization: `Bearer ${id}` } });
  await home.leaveProject(id);
  return { id: fresh, link: inviteLink(base64url(secret)) };
}

async function introduce(db: ProjectDb, home: HomeDb) {
  await db.introduce(me, (await home.name()) ?? "?");
}

async function addProject(home: HomeDb, secret: Uint8Array) {
  const id = await accessKey(secret);
  await home.addProject(id, base64url(secret));
  return id;
}

// For a project that `useProjects` hasn't opened yet, such as one just added.
async function withProject<T>(
  project: { id: string; secret: string },
  run: (db: ProjectDb) => Promise<T>,
) {
  const db = client.open("project", project);
  try {
    return await run(db);
  } finally {
    void db.close();
  }
}

function accessKey(secret: Uint8Array) {
  return derive(secret, "tasks relay access");
}

async function derive(secret: Uint8Array, purpose: string): Promise<string> {
  const base = await crypto.subtle.importKey(
    "raw",
    secret as Uint8Array<ArrayBuffer>,
    "HKDF",
    false,
    ["deriveBits"],
  );
  const info = new TextEncoder().encode(purpose);
  const bits = await crypto.subtle.deriveBits(
    { name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info },
    base,
    128,
  );
  return base64url(new Uint8Array(bits));
}
