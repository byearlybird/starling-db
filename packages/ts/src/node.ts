import { readFileSync } from "node:fs";
import { initSync } from "./starlingdb.js";

initSync({ module: readFileSync(new URL("./starlingdb_bg.wasm", import.meta.url)) });

export { Db } from "./starlingdb.js";
export type * from "./starlingdb.js";
export { memoryFile } from "./memory-file";
export { diskFile } from "./disk-file";
