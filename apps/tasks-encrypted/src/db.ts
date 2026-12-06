import { defineDatabase } from "@starlingdb/worker";

export type Task = { title: string; done: boolean; createdAt: number };

export const Tasks = defineDatabase<{ tasks: Task }>()({
  queries: {
    tasks: (tx) => tx.query("tasks", { orderBy: { field: "createdAt" } }),
  },
  mutators: {
    add: (tx, title: string) =>
      tx.insert("tasks", crypto.randomUUID(), { title, done: false, createdAt: Date.now() }),
    setDone: (tx, id: string, done: boolean) => tx.update("tasks", id, { done }),
    rename: (tx, id: string, title: string) => tx.update("tasks", id, { title }),
    remove: (tx, id: string) => tx.delete("tasks", id),
  },
});

export const databases = { tasks: Tasks };
