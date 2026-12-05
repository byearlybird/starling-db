// Workers compile a `.wasm` file that is imported, so the database is ready as this module loads,
// and `Db` can be made in a constructor. It is core's own copy of the module that is set up, so
// `@starlingdb/core`'s exports work here too.
import module from "@starlingdb/core/starlingdb_bg.wasm";
import { initSync } from "@starlingdb/core/wasm";

initSync({ module });

export { Db } from "@starlingdb/core/wasm";
export type * from "@starlingdb/core/wasm";
export { answerSync, memoryFile } from "@starlingdb/core";
export type { SyncReply, SyncRequest } from "@starlingdb/core";
export { durableFile } from "./durable-file";
export type { SqlStorage } from "./durable-file";
export { SyncedObject } from "./synced-object";
