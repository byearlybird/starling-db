import { useEffect, useState } from "react";
import { importSecret } from "@starlingdb/core";
import { createHooks, type Opened } from "@starlingdb/react";
import { createClient, type OpenOptions } from "@starlingdb/worker";
import { base64url, unbase64url } from "./base64";
import { databases, type Home, type Project } from "./db";
import { personSecret } from "./secret";

// What a component gets from `useDatabase`. A handle from `client.open` fits too.
export type HomeDb = Opened<typeof Home>;
type ProjectDb = Opened<typeof Project>;

export const secret = personSecret();
const mySecret = unbase64url(secret);
// Awaited here, because the client's openers must be synchronous.
// `me` is derived for a different purpose than the home's access key. The other members all see
// this ID in `members`, so it must not let them sync this person's home.
const [homeKey, me, homeSecret] = await Promise.all([
  accessKey(mySecret),
  derive(mySecret, "tasks member id"),
  importSecret(mySecret),
]);
export { me };

export type ProjectKey = { id: string; key: CryptoKey };

/**
 * Each project's key, by its secret as text. A key is imported once, and kept, because the
 * client's openers are synchronous and importing a key is not.
 */
const projectKeys = new Map<string, Promise<CryptoKey>>();

function keyFor(secret: string): Promise<CryptoKey> {
  let key = projectKeys.get(secret);
  if (!key) projectKeys.set(secret, (key = importSecret(unbase64url(secret))));
  return key;
}

function sealedAt(key: string, secret: CryptoKey): OpenOptions {
  return {
    file: `${key}.starling`,
    secret,
    sync: {
      url: "/api/sync",
      live: `/api/live?key=${key}`,
      headers: { Authorization: `Bearer ${key}` },
    },
  };
}

/**
 * The name of this browser's copy of the data, which stamps its writes. It is made once and kept,
 * so the copy has the same name every time.
 */
function deviceName(): string {
  let device = localStorage.getItem("starlingdb-device");
  if (!device) {
    device = crypto.randomUUID();
    localStorage.setItem("starlingdb-device", device);
  }
  return device;
}

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  device: deviceName(),
  open: {
    home: () => sealedAt(homeKey, homeSecret),
    project: ({ id, key }: ProjectKey) => sealedAt(id, key),
  },
});

export const { useDatabase, useQueries, useQuery, useSyncStatus } = createHooks(client);

/**
 * The projects this person joined, each one's name, and the projects they left.
 * Call it where the app stays mounted. A project is open, and so in step, only while this is
 * mounted.
 */
export function useProjects() {
  const { data: memberships } = useQuery("home", "memberships");
  const [keys, setKeys] = useState(() => new Map<string, CryptoKey>());
  const secrets = memberships?.map(({ values }) => values.secret) ?? [];
  useEffect(() => {
    let current = true;
    void Promise.all(secrets.map(keyFor)).then((imported) => {
      if (current) setKeys(new Map(secrets.map((secret, i) => [secret, imported[i]])));
    });
    return () => {
      current = false;
    };
  }, [secrets.join()]);

  const projects = (member: boolean) =>
    memberships?.flatMap(({ id, values }) => {
      const key = keys.get(values.secret);
      return values.member === member && key ? [{ id, secret: values.secret, key }] : [];
    }) ?? [];
  const joined = projects(true);
  const left = projects(false);
  const names = useQueries("project", joined, "name"); // In the order of `joined`.

  // Delete every left project, each time. This also catches a project left on another device.
  // Deleting a project that's already gone does nothing.
  useEffect(() => {
    for (const project of left) void client.open("project", project).destroy();
  }, [left.map(({ id }) => id).join()]);

  // Not loaded yet, or a key is still being imported, which would leave its project out.
  if (!memberships || !secrets.every((secret) => keys.has(secret))) return undefined;
  return {
    joined: joined.map((project, i) => ({ ...project, name: names[i].data })),
    left: left.map(({ id }) => id),
  };
}

export async function createProject(home: HomeDb, name: string) {
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const id = await addProject(home, secret);
  await withProject({ id, key: await keyFor(base64url(secret)) }, async (db) => {
    await db.mutate.create(name);
    await introduce(db, home);
  });
  return id;
}

export async function joinProject(home: HomeDb, projectSecret: string) {
  const secret = unbase64url(projectSecret);
  const id = await addProject(home, secret);
  await withProject({ id, key: await keyFor(projectSecret) }, async (db) => {
    await db.sync(); // Get its name and tasks before showing it.
    await introduce(db, home);
  });
  return id;
}

export function inviteLink(secret: string) {
  return `${location.origin}/#join=${secret}`;
}

export async function leaveProject(home: HomeDb, id: string, db: ProjectDb) {
  await db.mutate.leave(me);
  await db.sync().catch(() => {}); // Tell the others, if online.
  await home.mutate.leaveProject(id);
}

/** See "Removing someone" in the README. */
export async function removeMembers(home: HomeDb, id: string, db: ProjectDb, removed: string[]) {
  const everything = await db.query.everything();
  const secret = crypto.getRandomValues(new Uint8Array(32));
  const fresh = await addProject(home, secret);
  await withProject({ id: fresh, key: await keyFor(base64url(secret)) }, (db) =>
    db.mutate.copyFrom(everything, removed),
  );

  // A project's ID is its access key.
  await fetch("/api/close", { method: "POST", headers: { Authorization: `Bearer ${id}` } });
  await home.mutate.leaveProject(id);
  return { id: fresh, link: inviteLink(base64url(secret)) };
}

async function introduce(db: ProjectDb, home: HomeDb) {
  await db.mutate.introduce(me, (await home.query.name()) || "?");
}

async function addProject(home: HomeDb, secret: Uint8Array) {
  const id = await accessKey(secret);
  await home.mutate.addProject(id, base64url(secret));
  return id;
}

// For a project that `useProjects` hasn't opened yet, such as one just added.
async function withProject<T>(project: ProjectKey, run: (db: ProjectDb) => Promise<T>) {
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
