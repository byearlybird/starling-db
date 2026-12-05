import { Database } from "@starlingdb/worker";

export type Task = { title: string; done: boolean; createdAt: number };
type Member = { name: string; left: boolean };

export class Home extends Database<{
  projects: { secret: string; member: boolean };
  profile: { name: string };
}> {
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

  addProject(id: string, secret: string) {
    if (this.tx.get("projects", id)) this.tx.update("projects", id, { secret, member: true });
    else this.tx.insert("projects", id, { secret, member: true });
  }

  leaveProject(id: string) {
    this.tx.update("projects", id, { member: false });
  }
}

export class Project extends Database<{ info: { name: string }; tasks: Task; members: Member }> {
  name() {
    return this.tx.get("info", "project")?.name ?? "…";
  }

  create(name: string) {
    this.tx.insert("info", "project", { name });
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

  members() {
    return this.tx.query("members", { where: { left: false }, orderBy: { field: "name" } });
  }

  introduce(me: string, name: string) {
    if (this.tx.get("members", me)) this.tx.update("members", me, { name, left: false });
    else this.tx.insert("members", me, { name, left: false });
  }

  leave(me: string) {
    this.tx.update("members", me, { left: true });
  }

  everything(): Everything {
    return {
      info: this.tx.get("info", "project")!,
      tasks: this.tx.query("tasks"),
      members: this.tx.query("members"),
    };
  }

  copyFrom(from: Everything, removed: string[]) {
    this.tx.insert("info", "project", from.info);
    for (const { id, values } of from.tasks) this.tx.insert("tasks", id, values);
    for (const { id, values } of from.members)
      if (!removed.includes(id) && !values.left) this.tx.insert("members", id, values);
  }
}

type Everything = {
  info: { name: string };
  tasks: { id: string; values: Task }[];
  members: { id: string; values: Member }[];
};

export const databases = { home: Home, project: Project };
