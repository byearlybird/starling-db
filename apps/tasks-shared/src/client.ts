import { useEffect } from "react";
import { createHooks } from "@starlingdb/react";
import { createClient, type Handle, type OpenOptions } from "@starlingdb/worker";
import { personOf } from "../server/person";
import { databases, type Home } from "./db";
import { personKey } from "./identity";

export const key = personKey();
// Awaited here, because the client's openers must be synchronous.
export const person = await personOf(key);

export type HomeDb = Handle<typeof Home>;

function syncAt(path: string): OpenOptions["sync"] {
  return {
    url: `${path}/sync`,
    live: `${path}/live?key=${key}`,
    headers: { Authorization: `Bearer ${key}` },
  };
}

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  // Files are named by person, so each person who uses this browser has their own set.
  open: {
    home: () => ({ file: `${person}-home`, sync: syncAt("/api/home") }),
    project: (id: string) => ({
      file: `${person}-project-${id}`,
      sync: syncAt(`/api/projects/${id}`),
    }),
  },
});

export const { useDatabase, useDatabases, useQuery, useSyncStatus } = createHooks(client);

export function useProjects(home: HomeDb | undefined) {
  const memberships = useQuery(home, (home) => home.memberships());
  const ids = (member: boolean) =>
    memberships?.filter(({ values }) => values.member === member).map(({ id }) => id) ?? [];
  const joined = ids(true);
  const left = ids(false);
  const dbs = useDatabases("project", joined);

  // Remove every left project, each time. This also catches a project left while this device was
  // off. Removing a project that's already gone does nothing.
  useEffect(() => {
    for (const id of left) void client.remove("project", id);
  }, [left.join()]);

  return memberships && { open: joined.map((id, i) => ({ id, db: dbs[i] })), left };
}
