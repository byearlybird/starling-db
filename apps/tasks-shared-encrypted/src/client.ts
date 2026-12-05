// The person's databases: the client for them, its hooks, and what the page does with them.
//
// Like tasks-shared, each person has a home database listing their projects, and each project a
// database of its own. Here every one of them is sealed (tasks-encrypted), each with a secret of
// its own: the person's secret seals their home, and the home holds each project's secret. So:
//
//   - joining a project is writing its secret into the home: all the person's devices follow;
//   - inviting someone is giving them the project's secret, in a link;
//   - the server can't say who is in a project, so it can't take anyone out. Leaving someone out
//     is moving the project to a new secret (`removeMembers`) that they aren't given.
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
// Worked out once, before the client is made, so opening a database needs no waiting.
const homeKey = await accessKey(mySecret);
/** This person in each project's `members`: derived from their secret, but not their home's access key. */
export const me = await derive(mySecret, "tasks member id");

/** A sealed database: the relay, and the files here, know it by its access key. */
function sealedAt(key: string, secret: Uint8Array): OpenOptions {
  return { file: key, secret, sync: { url: "/api/sync", live: `/api/live?key=${key}`, headers: { Authorization: `Bearer ${key}` } } };
}

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    /** The person's own database: their name, and each project they're in with its secret. */
    home: () => sealedAt(homeKey, mySecret),
    /** A project, as the home database lists it: its ID is its access key. */
    project: ({ id, secret }: { id: string; secret: string }) => sealedAt(id, unbase64url(secret)),
  },
});

export const { useDatabase, useDatabases, useQuery, useSyncStatus } = createHooks(client);

/**
 * The person's projects, as the home database lists them. `open` has a database for each one
 * they're in, open while the component is: each `db` is `undefined` until it's open. `left` has
 * the IDs of those they left, whose files here are deleted. `undefined` until the list is known.
 */
export function useProjects(home: HomeDb | undefined) {
  const memberships = useQuery(home, (home) => home.memberships());
  const projects = (member: boolean) => memberships?.filter(({ values }) => values.member === member).map(({ id, values }) => ({ id, secret: values.secret })) ?? [];
  const joined = projects(true);
  const left = projects(false);
  const dbs = useDatabases("project", joined);

  // Read from the home database, so one left on another device goes here too. Removing one that's already gone does nothing.
  useEffect(() => {
    for (const project of left) void client.remove("project", project);
  }, [left.map(({ id }) => id).join()]);

  return memberships && { open: joined.map((project, i) => ({ ...project, db: dbs[i] })), left: left.map(({ id }) => id) };
}

// ---- what the page does ----

/** A new project: a new secret, written into the home. It needs no server, so it works offline. */
export async function createProject(home: HomeDb, name: string) {
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const id = await addProject(home, secret);
  await withProject({ id, secret: base64url(secret) }, async (db) => {
    await db.create(name);
    await introduce(db, home);
  });
  return id;
}

/** Joins the project whose secret the invite link carries. */
export async function joinProject(home: HomeDb, projectSecret: string) {
  const secret = unbase64url(projectSecret);
  const id = await addProject(home, secret);
  await withProject({ id, secret: projectSecret }, async (db) => {
    await db.sync(); // to have its name and tasks before showing it
    await introduce(db, home);
  });
  return id;
}

/** The link that adds whoever opens it to the project: the project's secret itself. */
export function inviteLink(secret: string) {
  return `${location.origin}/#join=${secret}`;
}

/** Leaves the project, on all of this person's devices. */
export async function leaveProject(home: HomeDb, id: string, db: ProjectDb) {
  await db.leave(me);
  await db.sync().catch(() => {}); // tell the others, if online
  await home.leaveProject(id);
}

/**
 * Leaves `removed` out of the project, the only way it can be done when the server knows no one:
 * copies the project to a new secret, closes the old relay (which deletes what it holds), and
 * returns the new invite link, for the members who stay. They lose the project until they open it.
 */
export async function removeMembers(home: HomeDb, id: string, db: ProjectDb, removed: string[]) {
  const everything = await db.everything();
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const fresh = await addProject(home, secret);
  await withProject({ id: fresh, secret: base64url(secret) }, (db) => db.copyFrom(everything, removed));

  await fetch("/api/close", { method: "POST", headers: { Authorization: `Bearer ${id}` } });
  await home.leaveProject(id);
  return { id: fresh, link: inviteLink(base64url(secret)) };
}

/** Adds this person to the project's `members`, so the others see who's in. */
async function introduce(db: ProjectDb, home: HomeDb) {
  await db.introduce(me, (await home.name()) ?? "?");
}

/** Puts the project with `secret` in the home database, which opens it on all the person's devices. Its ID is its access key. */
async function addProject(home: HomeDb, secret: Uint8Array) {
  const id = await accessKey(secret);
  await home.addProject(id, base64url(secret));
  return id;
}

/** Runs `run` on a project, open for as long as it takes: before `useProjects` has it open, as just after adding it. */
async function withProject<T>(project: { id: string; secret: string }, run: (db: ProjectDb) => Promise<T>) {
  const db = client.open("project", project);
  try {
    return await run(db);
  } finally {
    void db.close();
  }
}

/** The key a relay knows a database by: a device needs it to sync, but it reveals nothing of the secret. */
function accessKey(secret: Uint8Array) {
  return derive(secret, "tasks relay access");
}

/** 16 bytes derived from `secret` with HKDF, in base64url: they reveal nothing of the secret. */
async function derive(secret: Uint8Array, purpose: string): Promise<string> {
  const base = await crypto.subtle.importKey("raw", secret as Uint8Array<ArrayBuffer>, "HKDF", false, ["deriveBits"]);
  const info = new TextEncoder().encode(purpose);
  const bits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info }, base, 128);
  return base64url(new Uint8Array(bits));
}
