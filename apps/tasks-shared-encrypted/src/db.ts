import { defineDatabase } from "@starlingdb/worker";

export type Task = { title: string; done: boolean; createdAt: number };
type Member = { name: string; left: boolean };

export const Home = defineDatabase<{
  projects: { secret: string; member: boolean };
  profile: { name: string };
}>()({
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
    addProject(tx, id: string, secret: string) {
      if (tx.get("projects", id)) tx.update("projects", id, { secret, member: true });
      else tx.insert("projects", id, { secret, member: true });
    },
    leaveProject: (tx, id: string) => tx.update("projects", id, { member: false }),
  },
});

export const Project = defineDatabase<{ info: { name: string }; tasks: Task; members: Member }>()({
  queries: {
    name: (tx) => tx.get("info", "project")?.name ?? "…",
    tasks: (tx) => tx.query("tasks", { orderBy: { field: "createdAt" } }),
    /** The members who haven't left, by name. `me` is the member who asks. */
    members: (tx, me: string) =>
      tx
        .query("members", { where: { left: false }, orderBy: { field: "name" } })
        .map(({ id, values }) => ({ id, name: values.name, you: id === me })),
    everything: (tx): Everything => ({
      info: tx.get("info", "project")!,
      tasks: tx.query("tasks"),
      members: tx.query("members"),
    }),
  },
  mutators: {
    create: (tx, name: string) => tx.insert("info", "project", { name }),
    rename: (tx, name: string) => tx.update("info", "project", { name }),
    add: (tx, title: string) =>
      tx.insert("tasks", crypto.randomUUID(), { title, done: false, createdAt: Date.now() }),
    setDone: (tx, id: string, done: boolean) => tx.update("tasks", id, { done }),
    renameTask: (tx, id: string, title: string) => tx.update("tasks", id, { title }),
    removeTask: (tx, id: string) => tx.delete("tasks", id),
    introduce(tx, me: string, name: string) {
      if (tx.get("members", me)) tx.update("members", me, { name, left: false });
      else tx.insert("members", me, { name, left: false });
    },
    leave: (tx, me: string) => tx.update("members", me, { left: true }),
    copyFrom(tx, from: Everything, removed: string[]) {
      tx.insert("info", "project", from.info);
      for (const { id, values } of from.tasks) tx.insert("tasks", id, values);
      for (const { id, values } of from.members)
        if (!removed.includes(id) && !values.left) tx.insert("members", id, values);
    },
  },
});

type Everything = {
  info: { name: string };
  tasks: { id: string; values: Task }[];
  members: { id: string; values: Member }[];
};

export const databases = { home: Home, project: Project };
