// starlingdb in a Cloudflare Durable Object: one copy that every device of a user syncs with.
//
//   import { SyncedObject } from "@starlingdb/cloudflare";
//
//   export class Account extends SyncedObject<Env> {}
//
// `SyncedObject` (synced-object.ts) is the whole server. To write the object yourself, put a `Db`
// in its storage with `durableFile`, and answer each request with `answerSync`:
//
//   import { DurableObject } from "cloudflare:workers";
//   import { Db, answerSync, durableFile, type SyncRequest } from "@starlingdb/cloudflare";
//
//   export class UserDb extends DurableObject {
//     db = new Db(durableFile(this.ctx.storage), "server");
//     sync(request: SyncRequest) {
//       return answerSync(this.db, request);
//     }
//   }
//
// An object runs one call at a time and `Db` is synchronous, so nothing comes between a request's
// merge and its answer. `examples/cloudflare` is a whole Worker.
//
// Workers compile a `.wasm` file that is imported, so the database is ready as this module loads:
// there is no `init` to await, and `Db` can be made in a constructor. It is core's own copy of the
// module that is set up, so `@starlingdb/core`'s exports work here too.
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
