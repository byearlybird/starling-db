import { defineDatabase } from "@starlingdb/worker";

export type Task = { title: string; done: boolean; createdAt: number };

export const Home = defineDatabase<{ projects: { member: boolean }; profile: { name: string } }>()({
  queries: {
    /** Empty until the person has given a name. */
    name: (tx) => tx.get("profile", "me")?.name ?? "",
    memberships: (tx) => tx.query("projects"),
  },
  mutators: {
    setName(tx, name: string) {
      if (tx.get("profile", "me")) tx.update("profile", "me", { name });
      else tx.insert("profile", "me", { name });
    },
  },
});

export const Project = defineDatabase<{ info: { name: string }; tasks: Task }>()({
  queries: {
    name: (tx) => tx.get("info", "project")?.name ?? "…",
    tasks: (tx) => tx.query("tasks", { orderBy: { field: "createdAt" } }),
  },
  mutators: {
    rename: (tx, name: string) => tx.update("info", "project", { name }),
    add: (tx, title: string) =>
      tx.insert("tasks", crypto.randomUUID(), { title, done: false, createdAt: Date.now() }),
    setDone: (tx, id: string, done: boolean) => tx.update("tasks", id, { done }),
    renameTask: (tx, id: string, title: string) => tx.update("tasks", id, { title }),
    removeTask: (tx, id: string) => tx.delete("tasks", id),
  },
});

export const databases = { home: Home, project: Project };
