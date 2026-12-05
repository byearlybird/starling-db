// The person's databases: the client for them, and its hooks. Each person has a home database, which lists the projects
// they're in, and each project has a database of its own. The library opens and syncs each one;
// `useProjects` decides which are open: one for each project the home database lists.
import { useEffect } from "react";
import { createHooks } from "@starlingdb/react";
import { createClient, type Handle, type OpenOptions } from "@starlingdb/worker";
import { personOf } from "../server/person";
import { databases, type Home } from "./db";
import { personKey } from "./identity";

export const key = personKey();
/** The person's ID, as the server and other members know them. Worked out once, before the client is made. */
export const person = await personOf(key);

export type HomeDb = Handle<typeof Home>;

/** Where a database syncs: the server answers at `<path>/sync`, and says "changed" on `<path>/live`. */
function syncAt(path: string): OpenOptions["sync"] {
  return { url: `${path}/sync`, live: `${path}/live?key=${key}`, headers: { Authorization: `Bearer ${key}` } };
}

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    /** The person's own database: their name, and the projects they're in. */
    // One set of files for each person who uses this browser.
    home: () => ({ file: `${person}-home`, sync: syncAt("/api/home") }),
    project: (id: string) => ({ file: `${person}-project-${id}`, sync: syncAt(`/api/projects/${id}`) }),
  },
});

export const { useDatabase, useDatabases, useQuery, useSyncStatus } = createHooks(client);

/**
 * The person's projects, as the home database lists them. `open` has a database for each one
 * they're in, open while the component is: each `db` is `undefined` until it's open. `left` has
 * the IDs of those they left or were removed from, whose files here are deleted. `undefined`
 * until the list is known.
 */
export function useProjects(home: HomeDb | undefined) {
  const memberships = useQuery(home, (home) => home.memberships());
  const ids = (member: boolean) => memberships?.filter(({ values }) => values.member === member).map(({ id }) => id) ?? [];
  const joined = ids(true);
  const left = ids(false);
  const dbs = useDatabases("project", joined);

  // Read from the home database, so one left while this device was off goes too. Removing one that's already gone does nothing.
  useEffect(() => {
    for (const id of left) void client.remove("project", id);
  }, [left.join()]);

  return memberships && { open: joined.map((id, i) => ({ id, db: dbs[i] })), left };
}
