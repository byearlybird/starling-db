// The "Build a multi-database app" guide shows the regions of this file. `bun run --filter docs check` checks their types.
import { createClient, defineDatabase } from "@starlingdb/worker";
import { Db, diskFile } from "@starlingdb/core/node";
import { handleSync } from "@starlingdb/core/http";

declare const device: string;
declare const projectId: string;

type Task = { title: string; done: boolean };

const Project = defineDatabase<{ tasks: Task }>()({
  queries: {
    all: (tx) => tx.query("tasks", { orderBy: { title: "asc" } }),
  },
  mutators: {
    add: (tx, title: string) => tx.insert("tasks", crypto.randomUUID(), { title, done: false }),
  },
});

// #region client
export const client = createClient(
  { project: Project },
  {
    worker: () => new Worker(new URL("./db.worker.ts", import.meta.url), { type: "module" }),
    device,
    open: {
      // One file for each project. The ID picks the file and where it syncs.
      project: (projectId: string) => ({
        file: `project-${projectId}.starling`,
        sync: { url: `/api/projects/${projectId}/sync` },
      }),
    },
  },
);
// #endregion

// #region use
const project = client.open("project", projectId);

await project.mutate.add("Draft the launch post");
const tasks = await project.query.all();
// #endregion

// #region delete
await client.open("project", projectId).destroy(); // deletes this project's file from this browser
// #endregion

declare function userIdOf(request: Request): Promise<string | undefined>;
declare function isMember(userId: string, projectId: string): Promise<boolean>;

// #region server
// One copy for each project, not for each user: every member syncs with the same copy.
const copies = new Map<string, Db>();

function copyFor(projectId: string): Db {
  let db = copies.get(projectId);
  if (!db) {
    db = new Db(diskFile(`/data/project-${projectId}.starling`), "server");
    copies.set(projectId, db);
  }
  return db;
}

// Answers POST /api/projects/:projectId/sync
async function handle(request: Request, projectId: string): Promise<Response> {
  const userId = await userIdOf(request); // your own sign-in check
  if (!userId) return new Response("Unauthorized", { status: 401 });
  // Your own member list, kept outside the database. See below.
  if (!(await isMember(userId, projectId))) return new Response("Forbidden", { status: 403 });
  return handleSync(request, copyFor(projectId));
}
// #endregion

export { tasks, handle };
