import { load } from "./load";
import { memoryFile } from "./memory-file";
import { openDb } from "./open-db";
import type { OpenOptions } from "./open-db";
import type { Collections, Db, Untyped } from "./starling-db.js";

/**
 * Opens a new database in memory. It works anywhere, and is lost when the program ends. It starts
 * empty, or as a copy of `bytes`: a database's file, or what `toBytes` gave.
 *
 * @throws {DbError} "damaged" if `bytes` is not a database, and "invalid" if `device` is empty or
 * holds whitespace.
 * @example
 * const db = await openMemory();
 * const copy = await openMemory({ bytes: db.toBytes() });
 */
export async function openMemory<Schema extends Collections<Schema> = Untyped>({
  device,
  bytes,
}: OpenOptions & { bytes?: Uint8Array } = {}): Promise<Db<Schema>> {
  await load();
  return openDb<Schema>(memoryFile(bytes), device);
}
