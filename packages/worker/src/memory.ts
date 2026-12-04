// Both halves in one process, on databases in memory: for tests, and for trying a class out. A
// file keeps what it held when it's closed and opened again, as on disk; nothing lasts past the page.
//
//   const client = createClientInMemory({ tasks: Tasks }, { open: { tasks: () => ({ file: "tasks" }) } });
//   const db = client.open("tasks");
import { openInMemory, type SharedDb } from "starlingdb";
import { createClient, type Client, type Openers } from "./client.js";
import type { DatabaseClass } from "./database.js";
import { host } from "./host.js";
import type { Port } from "./protocol.js";

/** `createClient` without a worker: the same `open`, and no `worker`. */
export function createClientInMemory<Databases extends Record<string, DatabaseClass>, Open extends Openers<Databases>>(
  databases: Databases,
  options: { open: Open; device?: string },
): Client<Databases, Open> {
  const closed = new Map<string, Uint8Array>();
  const channel = new MessageChannel();
  host(channel.port1 as unknown as Port, databases, {
    async open(file, device): Promise<SharedDb> {
      const db = await openInMemory(device, closed.get(file));
      return {
        ...db,
        async close() {
          closed.set(file, await db.toBytes());
          await db.close();
        },
      };
    },
    async remove(file) {
      closed.delete(file);
    },
  });
  return createClient(databases, { worker: () => channel.port2 as unknown as Port, device: options.device ?? "memory", open: options.open });
}
