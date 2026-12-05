// Two devices of one user, syncing through the Worker in worker.js. Each is a database in memory
// here; in an app it is `open("app.starling", device)`. packages/cloudflare/tests/cloudflare.js tests the same.
//
//   bun devices.ts http://localhost:8787
import { openInMemory } from "../../packages/ts/dist/index.js"; // in an app: "@starlingdb/core"
import type { SyncReply, SyncRequest } from "../../packages/ts/dist/index.js";

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

const server = process.argv[2] ?? "http://localhost:8787";
const user = `user-${crypto.randomUUID()}`;

// All a device needs to sync: a way to get a request to the user's object and its answer back.
async function exchange(request: SyncRequest): Promise<SyncReply> {
  const response = await fetch(`${server}/sync/${user}`, { method: "POST", body: JSON.stringify(request) });
  if (!response.ok) throw new Error(`sync failed: ${response.status} ${await response.text()}`);
  return response.json();
}

const laptop = await openInMemory<Schema>("laptop");
const phone = await openInMemory<Schema>("phone");

await laptop.insert("todos", "a", { title: "Buy milk", done: false });
await laptop.sync(exchange);
// `sync` returns the records that arrived, for the app to show again.
console.log("arrived on the phone:", (await phone.sync(exchange)).changed);

// Each device changes another field of the same record while apart: both changes are kept.
await laptop.update("todos", "a", { title: "Buy oat milk" });
await phone.update("todos", "a", { done: true });
await laptop.sync(exchange);
await phone.sync(exchange);
await laptop.sync(exchange);
console.log("on the laptop:", await laptop.get("todos", "a"));
console.log("on the phone: ", await phone.get("todos", "a"));
console.log("the same records on both:", (await laptop.root()) === (await phone.root()));
