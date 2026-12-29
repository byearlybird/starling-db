// What works anywhere. web.ts opens a file in a browser, and node.ts opens one under Node and Bun.
export { openMemory } from "./open-memory";
export { memoryFile } from "./memory-file";
export type { OpenOptions } from "./open-db";
export { sync } from "./sync";
export type { Exchange, SyncCallOptions, Synced } from "./sync";
export type {
  Change,
  Changed,
  Collections,
  Db,
  DbError,
  ErrorCode,
  Found,
  Json,
  JsonLike,
  NotAsync,
  Order,
  Query,
  Scalar,
  ScalarField,
  Stamp,
  SyncFile,
  Syncer,
  SyncRangeReply,
  SyncReply,
  SyncRequest,
  Tx,
  Untyped,
  Where,
} from "./starling-db.js";
