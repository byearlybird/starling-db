import { defineConfig } from "tsdown";

export default defineConfig({
  entry: ["src/index.ts", "src/serve.ts", "src/memory.ts"],
  platform: "browser",
  dts: true,
  // Keeps the `.js` and `.d.ts` names the package's exports point at.
  fixedExtension: false,
});
