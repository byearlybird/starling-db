import { readFileSync } from "node:fs";
import { diskFile } from "./disk-file";
import { openDb } from "./open-db";
import type { OpenOptions } from "./open-db";
import { initSync } from "./starling-db.js";
import type { Collections, Db, SyncFile, Untyped } from "./starling-db.js";

// Done on import, so that `open` and `openFile` have nothing to wait for.
initSync({ module: readFileSync(new URL("./starling-db_bg.wasm", import.meta.url)) });

/**
 * Opens the database in the file at `path`, and creates it if it is not there. Its directory must
 * exist. The file belongs to this database until `close`: a second `open` throws "busy", here or in
 * another process. So open each file once, and keep the database.
 *
 * `path` is used as it is. If part of it comes from outside, such as a user's ID, make sure that it
 * cannot lead to another directory.
 *
 * @throws {DbError} "busy" if the file is open already, "not-found" if its directory is missing,
 * "damaged" if it is not a database, "invalid" if `path` is a directory, or if `device` is empty or
 * holds whitespace, and "io" if the system refuses the file.
 * @example
 * type Todo = { title: string; done: boolean };
 * const db = open<{ todos: Todo }>("/data/app.starling");
 * db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
 */
export function open<Schema extends Collections<Schema> = Untyped>(
  path: string,
  { device }: OpenOptions = {},
): Db<Schema> {
  return openDb<Schema>(diskFile(path), device);
}

/**
 * Opens the database in `file`, a file of your own, such as one that keeps its bytes in another
 * store. An empty file becomes an empty database. The file belongs to this database until `close`,
 * which closes the file once. Nothing locks it, as a `<path>.lock` does for `open`, so make sure
 * that nothing else reads or writes it meanwhile. If the database fails to open, the file is closed.
 *
 * Test the file with `checkFile`, from `@byearlybird/starling-db/testing`, before a database goes
 * in it.
 *
 * @throws {DbError} "damaged" if the file is not a database, and "invalid" if `device` is empty or
 * holds whitespace. What the file's own methods throw reaches you as "io".
 * @example
 * const db = openFile<{ todos: Todo }>(memoryFile(bytes), { device: "server" });
 * const reply = db.answerSync(request);
 * db.close();
 */
export function openFile<Schema extends Collections<Schema> = Untyped>(
  file: SyncFile,
  { device }: OpenOptions = {},
): Db<Schema> {
  return openDb<Schema>(closingOnce(file), device);
}

/**
 * A database that fails to open may close its file twice: the core closes a file it could not read,
 * and `openDb` closes whatever is left.
 */
function closingOnce(file: SyncFile): SyncFile {
  let isClosed = false;
  return {
    read: (buffer, options) => file.read(buffer, options),
    write: (bytes, options) => file.write(bytes, options),
    flush: () => file.flush(),
    getSize: () => file.getSize(),
    close() {
      if (isClosed) return;
      isClosed = true;
      file.close();
    },
  };
}
