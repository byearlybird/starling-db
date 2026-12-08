import { useEffect } from "react";
import { createHooks } from "@starlingdb/react";
import { createClient, type OpenOptions } from "@starlingdb/worker";
import { personOf } from "../server/person";
import { databases } from "./db";
import { personKey } from "./identity";

export const key = personKey();
// Awaited here, because the client's openers must be synchronous.
export const person = await personOf(key);

function syncAt(path: string): OpenOptions["sync"] {
  return {
    url: `${path}/sync`,
    live: `${path}/live?key=${key}`,
    headers: { Authorization: `Bearer ${key}` },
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
  // Files are named by person, so each person who uses this browser has their own set.
  open: {
    home: () => ({ file: `${person}-home.starling`, sync: syncAt("/api/home") }),
    project: (id: string) => ({
      file: `${person}-project-${id}.starling`,
      sync: syncAt(`/api/projects/${id}`),
    }),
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
  const ids = (member: boolean) =>
    memberships?.filter(({ values }) => values.member === member).map(({ id }) => id) ?? [];
  const joined = ids(true);
  const left = ids(false);
  const names = useQueries("project", joined, "name"); // In the order of `joined`.

  // Delete every left project, each time. This also catches a project left while this device was
  // off. Deleting a project that's already gone does nothing.
  useEffect(() => {
    for (const id of left) void client.open("project", id).destroy();
  }, [left.join()]);

  return (
    memberships && {
      // A project's name is `undefined` until it has loaded.
      joined: joined.map((id, i) => ({ id, name: names[i].data })),
      left,
    }
  );
}
