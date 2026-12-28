import { readFileSync } from "node:fs";
import { initSync } from "./starling-db.js";

initSync({ module: readFileSync(new URL("./starling-db_bg.wasm", import.meta.url)) });

export { Db } from "./starling-db.js";
export type * from "./starling-db.js";
export { memoryFile } from "./memory-file";
export { diskFile } from "./disk-file";
