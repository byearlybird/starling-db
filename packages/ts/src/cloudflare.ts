// The database in a Cloudflare Durable Object: one copy that every device of a user syncs with.
//
//   import { DurableObject } from "cloudflare:workers";
//   import { Db, answerSync, durableFile, type SyncRequest } from "starlingdb/cloudflare";
//
//   export class UserDb extends DurableObject {
//     db = new Db(durableFile(this.ctx.storage), "server");
//     sync(request: SyncRequest) {
//       return answerSync(this.db, request);
//     }
//   }
//
// `SyncedObject` is that object written for you, with the sockets that tell devices of a change
// (see synced-object.ts).
//
// On a device, `db.sync((request) => …)` sends each request to that method and resolves to its
// answer. An object runs one call at a time and `Db` is synchronous, so nothing comes between a
// request's merge and its answer. `examples/cloudflare` is a whole Worker.
//
// Workers compile a `.wasm` file that is imported, so the database is ready as this module loads:
// there is no `init` to await, and `Db` can be made in a constructor.
import module from "./starlingdb_bg.wasm";
import { initSync } from "./starlingdb.js";

initSync({ module });

export * from "./server.js";
export { durableFile } from "./durable-file.js";
export { SyncedObject } from "./synced-object.js";
export type { SqlStorage } from "./durable-file.js";
