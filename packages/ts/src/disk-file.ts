// Only one `Db` may have a file open. Two would each write over the other's commits.
// JavaScript cannot lock a file. So while a file is open, a second file beside it, `<path>.lock`,
// names the process that has it open. This stops a second open on the same machine, in this
// process or another.
// It cannot stop an open on another machine that shares the disk, because this process cannot see
// that machine's processes. A lock from another machine is treated as left over from a machine
// that is gone.
//
// A lock file is written in full and then linked into place. Only one process can link it, so no
// process ever sees a half-written lock.
// A lock left by a process that is gone is removed by one process at a time: the process that
// holds `<path>.lock.break`.
import { randomUUID } from "node:crypto";
import {
  closeSync,
  constants,
  existsSync,
  fstatSync,
  fsyncSync,
  linkSync,
  openSync,
  readFileSync,
  readSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
  writeSync,
} from "node:fs";
import { hostname } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { dbError } from "./error";
import type { ErrorCode, SyncFile } from "./starling-db.js";

type Lock = {
  pid: number;
  host: string;
  /** When the process started, if the system reports it. A later process with the same pid has a different start time. */
  started?: string;
  /** Unique to this lock. It tells this lock apart from any other lock that names the same process. */
  token: string;
};

/** How long a `.lock.break` file counts as in use. A process holds one for only a few file operations. */
const BREAK_MS = 5000;

const CODE_BY_ERRNO: Partial<Record<string, ErrorCode>> = {
  ENOENT: "not-found",
  EISDIR: "invalid",
};

function errnoOf(error: unknown): string | undefined {
  if (!(error instanceof Error) || !("code" in error)) return undefined;
  return typeof error.code === "string" ? error.code : undefined;
}

/** Returns when a process started, in the system's own units. `undefined` if the process is gone or the system is not Linux. */
function startOf(pid: number | "self"): string | undefined {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    // Split only the fields after the command's name. The name is in brackets and may hold spaces.
    return stat.slice(stat.lastIndexOf(")") + 2).split(" ")[19];
  } catch {
    return undefined;
  }
}

/** `undefined` if the text is not a lock, so nothing has the file. */
function parseLock(text: string): Lock | undefined {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return undefined;
  }
  if (typeof value !== "object" || value === null) return undefined;
  const { pid, host, started, token }: Partial<Record<keyof Lock, unknown>> = value;
  if (typeof pid !== "number" || !Number.isInteger(pid) || pid <= 0) return undefined;
  if (typeof host !== "string" || typeof token !== "string") return undefined;
  if (started !== undefined && typeof started !== "string") return undefined;
  return { pid, host, started, token };
}

function isHeld(lock: Lock): boolean {
  if (lock.host !== hostname()) return false;
  // On Linux this check is exact. The lock is held if a process with that pid started when the lock's process did.
  const started = startOf(lock.pid);
  if (started !== undefined && lock.started !== undefined) return started === lock.started;
  // Elsewhere, a lock naming this process's pid may come from an earlier process with the same pid.
  // The two cannot be told apart, so the lock counts as held.
  if (lock.pid === process.pid) return true;
  try {
    process.kill(lock.pid, 0); // Sends no signal. Throws if there is no such process.
    return true;
  } catch (error) {
    return errnoOf(error) === "EPERM"; // The process exists but belongs to another user.
  }
}

/** Creates `path` holding `content`, all at once, unless a file is already there. Returns whether it created the file. */
function createWhole(path: string, content: string): boolean {
  const draft = `${path}.${randomUUID()}`;
  writeFileSync(draft, content);
  try {
    linkSync(draft, path);
    return true;
  } catch (error) {
    if (errnoOf(error) !== "EEXIST") throw error;
    return false;
  } finally {
    rmSync(draft, { force: true });
  }
}

function textOf(path: string): string | undefined {
  try {
    return readFileSync(path, "utf8");
  } catch (error) {
    if (errnoOf(error) !== "ENOENT") throw error;
    return undefined;
  }
}

function isBreakFileStale(breakPath: string): boolean {
  const found = statSync(breakPath, { throwIfNoEntry: false });
  return found !== undefined && Date.now() - found.mtimeMs > BREAK_MS;
}

function lock(path: string, lockPath: string): string {
  const mine: Lock = {
    pid: process.pid,
    host: hostname(),
    started: startOf("self"),
    token: randomUUID(),
  };
  const breakPath = `${lockPath}.break`;
  for (let attempt = 0; attempt < 5; attempt++) {
    if (createWhole(lockPath, JSON.stringify(mine))) return mine.token;
    const found = textOf(lockPath);
    if (found === undefined) continue; // The lock was released in the meantime.
    const held = parseLock(found);
    if (held && isHeld(held)) {
      throw dbError(
        "busy",
        `${path} is open in process ${held.pid}: only one Db can have a file open. If no process has it, delete ${lockPath}`,
      );
    }
    // The lock is left over. Only the process with the break file removes it. It removes the lock
    // only if it is still the lock that was read, because another process may have replaced it
    // with its own by now.
    if (createWhole(breakPath, "")) {
      try {
        if (textOf(lockPath) === found) rmSync(lockPath, { force: true });
      } finally {
        rmSync(breakPath, { force: true });
      }
    } else if (isBreakFileStale(breakPath)) {
      rmSync(breakPath, { force: true }); // Left by a process that stopped while it held the break file.
    }
  }
  throw dbError("busy", `${path} is being opened by another process`);
}

/** Makes a new file's name in its directory survive a crash, on systems that allow it. */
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
 * Opens the file at `path`, and creates it empty if it is not there. Its directory must exist.
 * The file belongs to this process alone until it is closed. `Db.close` closes it.
 *
 * @throws {DbError} "not-found" if its directory is missing. "invalid" if `path` is a directory.
 * "busy" if another `Db` has the file open. "io" if the system refuses it, such as for want of
 * permission. The system's own error is the `cause`.
 */
export function diskFile(path: string): SyncFile {
  try {
    return openDiskFile(path);
  } catch (error) {
    if (!(error instanceof Error && "syscall" in error && error.syscall)) throw error;
    const code = CODE_BY_ERRNO[errnoOf(error) ?? ""] ?? "io";
    throw dbError(code, `${path} could not be opened: ${error.message}`, error);
  }
}

function openDiskFile(path: string): SyncFile {
  // Use one name for the file, however it was reached, so that every open of it meets the same lock.
  const full = existsSync(path)
    ? realpathSync(path)
    : join(realpathSync(dirname(resolve(path))), basename(path));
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
    flush: () => fsyncSync(descriptor),
    getSize: () => fstatSync(descriptor).size,
    // Never throws, because `Db` cannot handle the error. No data is lost: every commit was synced
    // when it was made.
    close() {
      if (closed) return;
      closed = true;
      try {
        closeSync(descriptor);
        if (textOf(lockPath)?.includes(token)) rmSync(lockPath, { force: true });
      } catch (error) {
        console.error(`starling-db: closing ${path} failed`, error);
      }
    },
  };
}
