// Every error that StarlingDB throws has a `code`, so that an app can tell errors apart without
// reading messages. The engine gives its own errors one. This makes the rest.
import type { DbError, ErrorCode } from "./starling-db.js";

/** Returns an error with `code`. `cause` is the error that led to it, if any. */
export function dbError(code: ErrorCode, message: string, cause?: unknown): DbError {
  const error = cause === undefined ? new Error(message) : new Error(message, { cause });
  return Object.assign(error, { code });
}
