import { defineConfig } from "tsdown";

export default defineConfig({
  entry: ["src/index.ts", "src/node.ts", "src/http.ts", "src/testing.ts"],
  platform: "neutral",
  dts: true,
  // Keeps the `.js` and `.d.ts` names the package's exports point at.
  fixedExtension: false,
  // wasm-bindgen writes starlingdb.js and its .wasm into dist before this runs. They stay as they
  // are, one copy that every entry and the `./wasm` export share, so the module is set up once.
  clean: false,
  external: [/^\.\/starlingdb(_bg)?\.(js|wasm)$/, /^node:/],
});
