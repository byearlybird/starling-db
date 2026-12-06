// The "Web apps" guide shows each region of this file as a file of its own. `pnpm --filter docs check` checks their types.
import { Database, createClient } from "@starlingdb/worker";
import { serve } from "@starlingdb/worker/serve";

declare function render(): void;
declare function showBadge(status: string): void;

// #region db
// db.ts. Both the page and the worker import it.
type Task = { title: string; done: boolean };

export class Tasks extends Database<{ tasks: Task }> {
  add(title: string) {
    this.tx.insert("tasks", crypto.randomUUID(), { title, done: false });
  }
  toggle(id: string) {
    this.tx.update("tasks", id, { done: !this.tx.get("tasks", id)?.done });
  }
  all() {
    return this.tx.query("tasks", { orderBy: { field: "title" } });
  }
}

export const databases = { tasks: Tasks };
// #endregion

// #region worker
// db.worker.ts
serve(databases);
// #endregion

// #region client
// client.ts. This file runs in the page.
export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  open: {
    tasks: () => ({
      file: "tasks",
      sync: { url: "/api/sync", live: "/api/sync/live" }, // optional
    }),
  },
});
// #endregion

// #region use
const db = client.open("tasks");

await db.add("Buy milk"); // Runs in the worker, as one transaction.
const tasks = await db.all();

db.onChange(() => render()); // Runs after a write in any tab, or after a sync.
client.onStatus((status) => showBadge(status)); // "syncing", "synced" or "offline"
// #endregion

export { tasks };
