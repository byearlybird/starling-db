// The two kinds of database a person has, and what the page can do with each. Both sides import
// this: the worker runs the methods, each in one transaction, and the page calls them (see client.ts).
import { Database } from "@starlingdb/worker";

export type Task = { title: string; done: boolean; createdAt: number };

/** A person's own database: their name, and the projects they're in. The server writes `projects`. */
export class Home extends Database<{ projects: { member: boolean }; profile: { name: string } }> {
  name() {
    return this.tx.get("profile", "me")?.name;
  }

  setName(name: string) {
    if (this.tx.get("profile", "me")) this.tx.update("profile", "me", { name });
    else this.tx.insert("profile", "me", { name });
  }

  memberships() {
    return this.tx.query("projects");
  }
}

/** One project's database, shared by its members. */
export class Project extends Database<{ info: { name: string }; tasks: Task }> {
  name() {
    return this.tx.get("info", "project")?.name ?? "…";
  }

  rename(name: string) {
    this.tx.update("info", "project", { name });
  }

  tasks() {
    return this.tx.query("tasks", { orderBy: { field: "createdAt" } });
  }

  add(title: string) {
    this.tx.insert("tasks", crypto.randomUUID(), { title, done: false, createdAt: Date.now() });
  }

  setDone(id: string, done: boolean) {
    this.tx.update("tasks", id, { done });
  }

  renameTask(id: string, title: string) {
    this.tx.update("tasks", id, { title });
  }

  removeTask(id: string) {
    this.tx.delete("tasks", id);
  }
}

export const databases = { home: Home, project: Project };
