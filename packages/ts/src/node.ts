// The database under Node or Bun, in a file on disk: for a server that holds the copy its users'
// devices sync with.
//
//   import { Db, answerSync, diskFile } from "starlingdb/node";
//
//   const db = new Db<Schema>(diskFile("/data/user-1.starling"), "server");
//   const reply = answerSync(db, request);   // `request` is what a device's `db.sync` sent
//
// The database is ready as this module loads: there is no `init` to await.
import { readFileSync } from "node:fs";
import { initSync } from "./starlingdb.js";

initSync({ module: readFileSync(new URL("./starlingdb_bg.wasm", import.meta.url)) });

export * from "./server.js";
export { diskFile } from "./disk-file.js";
