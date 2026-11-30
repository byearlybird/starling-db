// A database's file on disk, through node:fs, for the wasm build under Node or Bun: `Db` reads and
// writes it as it does an OPFS file, through the same six methods.
//
//   const db = new Db<Schema>(diskFile("/data/user-1.starling"), "server");
//
// Only one `Db` may have a file open: two would each write over the other's commits. JavaScript
// cannot lock a file, so while a file is open a second file beside it, `<path>.lock`, names the
// process that has it. That stops a second open on the same machine, in this process or another.
// It cannot stop one on another machine that shares the disk, whose processes this one cannot
// see: there, a lock is treated as left over from a machine that is gone.
//
// A lock is made whole and then linked into place, which only one process can do, so none is ever
// seen half written. One left by a process that is gone is removed by one process at a time,
// while it has `<path>.lock.break`.
import { randomUUID } from "node:crypto";
import { closeSync, constants, existsSync, fstatSync, fsyncSync, ftruncateSync, linkSync, openSync, readFileSync, readSync, realpathSync, rmSync, statSync, writeFileSync, writeSync } from "node:fs";
import { hostname } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import type { SyncFile } from "./starlingdb.js";

type Lock = {
  pid: number;
  host: string;
  /** When the process started, if the system reports it. A later process with the same pid has another start time. */
  started?: string;
  /** Unique to this lock. It tells this lock apart from any other lock that names the same process. */
  token: string;
};

/** How long a `.lock.break` file counts as in use. A process holds one for only a few file operations. */
const BREAK_MS = 5000;

/** When a process started, in the system's own units. `undefined` if the process is gone or the system is not Linux. */
function startOf(pid: number | "self"): string | undefined {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    // The fields after the command's name, which is in brackets and may hold spaces.
    return stat.slice(stat.lastIndexOf(")") + 2).split(" ")[19];
  } catch {
    return undefined;
  }
}

/** Whether the process a lock names still has the file. */
function isHeld(lock: Lock): boolean {
  if (lock.host !== hostname() || !Number.isInteger(lock.pid) || lock.pid <= 0) return false;
  // On Linux this is exact: the lock is held if a process with that pid started when the lock's process did.
  const started = startOf(lock.pid);
  if (started !== undefined && lock.started !== undefined) return started === lock.started;
  // Elsewhere, a lock naming this process's pid may come from an earlier process with the same pid.
  // The two cannot be told apart, so the lock counts as held.
  if (lock.pid === process.pid) return true;
  try {
    process.kill(lock.pid, 0); // sends nothing: throws if there is no such process
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM"; // there is one, and it is another user's
  }
}

/** Creates `path` holding `content`, whole at once, unless there is a file there: returns whether it did. */
function createWhole(path: string, content: string): boolean {
  const draft = `${path}.${randomUUID()}`;
  writeFileSync(draft, content);
  try {
    linkSync(draft, path);
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
    return false;
  } finally {
    rmSync(draft, { force: true });
  }
}

/** The text of the file at `path`, or `undefined` if there is none. */
function textOf(path: string): string | undefined {
  try {
    return readFileSync(path, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    return undefined;
  }
}

/** Takes the lock at `lockPath` and returns its token, or throws if a running process has the file. */
function lock(path: string, lockPath: string): string {
  const mine: Lock = { pid: process.pid, host: hostname(), started: startOf("self"), token: randomUUID() };
  const breakPath = `${lockPath}.break`;
  for (let attempt = 0; attempt < 5; attempt++) {
    if (createWhole(lockPath, JSON.stringify(mine))) return mine.token;
    const found = textOf(lockPath);
    if (found === undefined) continue; // released in the meantime
    let held: Lock | undefined;
    try {
      held = JSON.parse(found);
    } catch {
      // Not a lock this wrote: nothing has the file.
    }
    if (held && isHeld(held)) {
      throw new Error(`${path} is open in process ${held.pid}: only one Db can have a file open. If no process has it, delete ${lockPath}`);
    }
    // The lock is left over. Only the process with the break file removes it, and only if it is
    // still the lock that was read: another process may have replaced it with its own by now.
    if (createWhole(breakPath, "")) {
      try {
        if (textOf(lockPath) === found) rmSync(lockPath, { force: true });
      } finally {
        rmSync(breakPath, { force: true });
      }
    } else if (Date.now() - (statSync(breakPath, { throwIfNoEntry: false })?.mtimeMs ?? Date.now()) > BREAK_MS) {
      rmSync(breakPath, { force: true }); // left by a process that stopped while it had it
    }
  }
  throw new Error(`${path} is being opened by another process`);
}

/** Makes a new file's name in its directory survive a crash, where the system can. */
function syncDirectory(path: string) {
  try {
    const descriptor = openSync(dirname(path), "r");
    try {
      fsyncSync(descriptor);
    } finally {
      closeSync(descriptor);
    }
  } catch {
    // Windows cannot open a directory. The file's own bytes are synced either way.
  }
}

/**
 * The file at `path`, created empty if it is not there; its directory must exist. It is this
 * process's alone until closed, which `Db.close` does.
 */
export function diskFile(path: string): SyncFile {
  // One name for the file however it was reached, so that every open of it meets the same lock.
  const full = existsSync(path) ? realpathSync(path) : join(realpathSync(dirname(resolve(path))), basename(path));
  const lockPath = `${full}.lock`;
  const token = lock(path, lockPath);
  let descriptor: number;
  try {
    descriptor = openSync(full, constants.O_RDWR | constants.O_CREAT);
    syncDirectory(full);
  } catch (error) {
    rmSync(lockPath, { force: true });
    throw error;
  }
  let closed = false;

  return {
    read: (buffer, { at }) => readSync(descriptor, buffer, 0, buffer.length, at),
    write: (bytes, { at }) => writeSync(descriptor, bytes, 0, bytes.length, at),
    truncate: (lengthBytes) => ftruncateSync(descriptor, lengthBytes),
    flush: () => fsyncSync(descriptor),
    getSize: () => fstatSync(descriptor).size,
    // Never throws: `Db` cannot be told, and every commit was synced when it was made.
    close() {
      if (closed) return;
      closed = true;
      try {
        closeSync(descriptor);
        if (textOf(lockPath)?.includes(token)) rmSync(lockPath, { force: true });
      } catch (error) {
        console.error(`starlingdb: closing ${path} failed`, error);
      }
    },
  };
}
