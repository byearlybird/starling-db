// Sets up the WebAssembly module, once, wherever the package runs.
// A browser, a worker, Bun and Deno fetch the .wasm file by its URL. Node cannot fetch a file, so
// there the file is read from disk instead. `process.getBuiltinModule` reaches `node:fs` without
// an import, which a bundler for the browser would try to follow.
import init, { initSync } from "./starling-db.js";

let ready: Promise<void> | undefined;

/** Resolves once the module is ready. Safe to call more than once. */
export function load(): Promise<void> {
  ready ??= setUp().catch((error) => {
    ready = undefined; // So that the next call tries again.
    throw error;
  });
  return ready;
}

async function setUp(): Promise<void> {
  const url = new URL("./starling-db_bg.wasm", import.meta.url);
  const fs =
    url.protocol === "file:"
      ? (globalThis as { process?: NodeJS.Process }).process?.getBuiltinModule?.("node:fs")
      : undefined;
  if (fs) initSync({ module: fs.readFileSync(url) });
  else await init();
}
