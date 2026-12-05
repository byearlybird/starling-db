import { defineConfig } from "tsdown";

export default defineConfig({
  entry: ["src/index.ts"],
  platform: "browser",
  dts: true,
  // Keeps the `.js` and `.d.ts` names the package's exports point at.
  fixedExtension: false,
});
