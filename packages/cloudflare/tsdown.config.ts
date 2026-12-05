import { defineConfig } from "tsdown";

export default defineConfig({
  entry: ["src/index.ts"],
  platform: "neutral",
  dts: true,
  // Keeps the `.js` and `.d.ts` names the package's exports point at.
  fixedExtension: false,
  external: ["cloudflare:workers", /^@starlingdb\/core/],
});
