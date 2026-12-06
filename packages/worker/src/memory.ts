import { openInMemory, type SharedDb } from "@starlingdb/core";
import { createClient, type Client, type Openers } from "./client";
import type { DatabaseDefinition } from "./database";
import { host } from "./host";
import type { Port } from "./protocol";

/**
 * `createClient` without a worker, on databases in memory.
 * A file keeps what it held when it's closed and opened again, as on disk. Nothing lasts past the
 * page.
 */
export function createClientInMemory<
  Databases extends Record<string, DatabaseDefinition>,
  Open extends Openers<Databases>,
>(databases: Databases, options: { open: Open; device?: string }): Client<Databases, Open> {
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
  return createClient(databases, {
    worker: () => channel.port2 as unknown as Port,
    device: options.device ?? "memory",
    open: options.open,
  });
}
