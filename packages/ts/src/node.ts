import { readFileSync } from "node:fs";
import { initSync } from "./starlingdb.js";

initSync({ module: readFileSync(new URL("./starlingdb_bg.wasm", import.meta.url)) });

export * from "./server";
export { diskFile } from "./disk-file";
