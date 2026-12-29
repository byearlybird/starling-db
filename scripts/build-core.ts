// Builds `@byearlybird/starling-db` into packages/ts/dist: the crate as WebAssembly, then the TypeScript around it.
import { $ } from "bun";

const root = `${import.meta.dir}/..`;
const src = `${root}/packages/ts/src`;
const dist = `${root}/packages/ts/dist`;
const target = "wasm32-unknown-unknown";

$.cwd(root);

await $`rm -rf ${dist}`;
await $`cargo build -p starling-db --lib --release --target ${target}`;
await $`target/tools/bin/wasm-bindgen --target web --out-name starling-db --out-dir ${dist} target/${target}/release/starling_db.wasm`;

// `disk-file` is for tests/. package.json does not export it.
const entries = ["index", "node", "testing", "web", "disk-file"];
const { logs } = await Bun.build({
  entrypoints: entries.map((entry) => `${src}/${entry}.ts`),
  outdir: dist,
  target: "browser",
  packages: "external",
  // wasm-bindgen wrote starling-db.js and its .wasm into dist. They stay as they are: one copy that
  // every entry and the `./wasm` export share. So the module is set up once.
  external: ["*/starling-db.js", "node:*"],
  splitting: true,
  dts: true,
});
for (const log of logs) console.warn(log);
