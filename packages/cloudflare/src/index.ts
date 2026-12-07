// Workers compile an imported `.wasm` file ahead of time. So the database is ready as soon as this
// module loads, and `Db` can be made in a constructor.
// This sets up core's own copy of the module, so `@starlingdb/core`'s exports work here too.
import module from "@starlingdb/core/starlingdb_bg.wasm";
import { initSync } from "@starlingdb/core/wasm";

initSync({ module });

export { Db, recordDiff, recordFields, recordText } from "@starlingdb/core/wasm";
export type * from "@starlingdb/core/wasm";
export { memoryFile } from "@starlingdb/core";
export type { SyncReply, SyncRequest } from "@starlingdb/core";
export { durableFile } from "./durable-file";
export type { SqlStorage } from "./durable-file";
export { SyncedObject } from "./synced-object";
