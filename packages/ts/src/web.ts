import { dbError } from "./error";
import { load } from "./load";
import { openDb } from "./open-db";
import type { OpenOptions } from "./open-db";
import type { Collections, Db, Untyped } from "./starling-db.js";

// A tab that closes or loads again frees its file a moment later, so `open` must not fail at once.
const BUSY_WAIT_MS = 1000;
const BUSY_RETRY_MS = 10;

/**
 * Opens the database `name` in the browser's storage for this site (OPFS), and creates it if it is
 * not there. Works only in a dedicated worker. The file belongs to this database until `close`: a second
 * `open`, such as in another tab, rejects with "busy".
 *
 * @throws {DbError} "busy" if the file is open already, "damaged" if it is not a database, "invalid"
 * outside a dedicated worker, or if `device` is empty or holds whitespace, and "io" if the browser
 * refuses the file.
 * @example
 * type Todo = { title: string; done: boolean };
 * const db = await open<{ todos: Todo }>("app.starling");
 * db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
 */
export async function open<Schema extends Collections<Schema> = Untyped>(
  name: string,
  { device }: OpenOptions = {},
): Promise<Db<Schema>> {
  await load();
  return openDb<Schema>(await openFile(name), device);
}

/**
 * Deletes the database `name`. Does nothing if there is none.
 *
 * @throws {DbError} "busy" if it is open, "invalid" outside a dedicated worker, and "io" if the
 * browser refuses to delete it.
 */
export async function remove(name: string): Promise<void> {
  const directory = await root();
  try {
    await directory.removeEntry(name);
  } catch (error) {
    if (isNamed(error, "NotFoundError")) return;
    if (isNamed(error, "NoModificationAllowedError")) {
      throw dbError("busy", `${name} is open, so it cannot be deleted`, error);
    }
    throw dbError("io", `${name} could not be deleted`, error);
  }
}

/** The names of all the files in the browser's storage for this site, in no order. */
export async function list(): Promise<string[]> {
  const names: string[] = [];
  for await (const [name, { kind }] of (await root()).entries()) {
    if (kind === "file") names.push(name);
  }
  return names;
}

async function openFile(name: string): Promise<FileSystemSyncAccessHandle> {
  const directory = await root();
  const giveUpAtMs = performance.now() + BUSY_WAIT_MS;
  for (;;) {
    try {
      const file = await directory.getFileHandle(name, { create: true });
      return await file.createSyncAccessHandle();
    } catch (error) {
      if (!isNamed(error, "NoModificationAllowedError")) {
        throw dbError("io", `${name} could not be opened`, error);
      }
      if (performance.now() > giveUpAtMs) {
        throw dbError("busy", `${name} is already open, such as in another tab`, error);
      }
      await new Promise((resolve) => setTimeout(resolve, BUSY_RETRY_MS));
    }
  }
}

function isNamed(error: unknown, name: string): boolean {
  return error instanceof DOMException && error.name === name;
}

async function root(): Promise<FileSystemDirectoryHandle> {
  const canOpen =
    typeof navigator !== "undefined" &&
    typeof navigator.storage?.getDirectory === "function" &&
    typeof FileSystemFileHandle !== "undefined" &&
    "createSyncAccessHandle" in FileSystemFileHandle.prototype;
  if (!canOpen) {
    throw dbError(
      "invalid",
      "this needs the origin private file system, which browsers give only to a dedicated worker. Open the database in one, or use `openMemory()`",
    );
  }
  try {
    return await navigator.storage.getDirectory();
  } catch (error) {
    throw dbError("io", "the browser refused this site's file storage", error);
  }
}
