// The tasks database: what it holds, and what the page can do with it. Both sides import this:
// the worker runs the methods, each in one transaction, and the page calls them (see client.ts).
import { Database } from "@starlingdb/worker";

export type Task = { title: string; done: boolean; createdAt: number };

export class Tasks extends Database<{ tasks: Task }> {
  add(title: string) {
    this.tx.insert("tasks", crypto.randomUUID(), { title, done: false, createdAt: Date.now() });
  }

  setDone(id: string, done: boolean) {
    this.tx.update("tasks", id, { done });
  }

  rename(id: string, title: string) {
    this.tx.update("tasks", id, { title });
  }

  remove(id: string) {
    this.tx.delete("tasks", id);
  }

  tasks() {
    return this.tx.query("tasks", { orderBy: { field: "createdAt" } });
  }
}

export const databases = { tasks: Tasks };
