// The "JavaScript" and "React" web guides show each region of this file as a file of its own. `bun run --filter docs check` checks their types.
import { createClient, defineDatabase } from "@starlingdb/worker";
import { serve } from "@starlingdb/worker/serve";

// These snippets are checked as worker code. The page's storage is declared here for the one that runs in the page.
declare const localStorage: {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
};
declare function render(): void;
declare function showBadge(status: string): void;

// #region db
// db.ts. Both the page and the worker import it.
type Task = { title: string; done: boolean };

export const Tasks = defineDatabase<{ tasks: Task }>()({
  queries: {
    all: (tx) => tx.query("tasks", { orderBy: { title: "asc" } }),
  },
  mutators: {
    add: (tx, title: string) => tx.insert("tasks", crypto.randomUUID(), { title, done: false }),
    toggle: (tx, id: string) => tx.update("tasks", id, { done: !tx.get("tasks", id)?.done }),
  },
});

export const databases = { tasks: Tasks };
// #endregion

// #region worker
// db.worker.ts
serve(databases);
// #endregion

// #region client
// client.ts. This file runs in the page.
// The name of this browser's copy of the data. Make it once and keep it.
let device = localStorage.getItem("device");
if (!device) {
  device = crypto.randomUUID();
  localStorage.setItem("device", device);
}

export const client = createClient(databases, {
  worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
  device,
  open: {
    tasks: () => ({
      file: "tasks.starling",
      sync: { url: "/api/sync", live: "/api/sync/live" }, // optional
    }),
  },
});
// #endregion

// #region use
const db = client.open("tasks");

await db.mutate.add("Buy milk"); // Runs in the worker, as one transaction.
const tasks = await db.query.all();

db.onChange(() => render()); // Runs after a write in any tab, or after a sync.
client.onStatus((status) => showBadge(status)); // "syncing", "synced" or "offline"
// #endregion

export { tasks };
