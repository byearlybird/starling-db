import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

/** Resolves a path relative to this file, because `vp` runs both from the root and from each package. */
const path = (fromRoot: string) => fileURLToPath(new URL(fromRoot, import.meta.url));

// Keeps the `.js` and `.d.ts` file names that the packages' exports point at.
const library = { dts: true, fixedExtension: false } as const;

export default defineConfig({
  pack: [
    {
      ...library,
      name: "core",
      cwd: path("packages/ts"),
      // `sealed.ts` is built on its own for this package's tests, which open the two databases of a
      // sealed pair apart. It is not in the package's exports, so apps cannot import it.
      entry: ["src/index.ts", "src/node.ts", "src/http.ts", "src/testing.ts", "src/sealed.ts"],
      platform: "neutral",
      // wasm-bindgen writes starlingdb.js and its .wasm into dist before this runs. They stay as they
      // are: one copy that every entry and the `./wasm` export share. So the module is set up once.
      clean: false,
      deps: { neverBundle: [/^\.\/starlingdb(_bg)?\.(js|wasm)$/, /^node:/] },
    },
    {
      ...library,
      name: "cloudflare",
      cwd: path("packages/cloudflare"),
      entry: ["src/index.ts"],
      platform: "neutral",
      deps: { neverBundle: ["cloudflare:workers", /^@starlingdb\/core/] },
    },
    {
      ...library,
      name: "editor",
      cwd: path("packages/editor"),
      entry: ["src/index.ts"],
      platform: "browser",
    },
    {
      ...library,
      name: "worker",
      cwd: path("packages/worker"),
      entry: ["src/index.ts", "src/serve.ts", "src/memory.ts"],
      platform: "browser",
    },
    {
      ...library,
      name: "cli",
      cwd: path("packages/cli"),
      entry: ["src/cli.ts"],
      dts: false,
      platform: "node",
      deps: { neverBundle: [/^@starlingdb\/core/, /^node:/] },
    },
    {
      ...library,
      name: "react",
      cwd: path("packages/react"),
      entry: ["src/index.ts"],
      platform: "browser",
    },
  ],
  test: {
    projects: [
      {
        // Loads the WebAssembly from disk. The default entry fetches it, and Node cannot fetch a file.
        test: { name: "core", root: path("packages/ts"), setupFiles: ["@starlingdb/core/node"] },
      },
      { test: { name: "editor", root: path("packages/editor") } },
      {
        test: {
          name: "worker",
          root: path("packages/worker"),
          setupFiles: ["@starlingdb/core/node"],
        },
      },
      // Runs the built `dist/cli.js`, as people will, so build the package first. Each test starts a process per
      // command, which a slow machine cannot finish in the default 5 seconds.
      { test: { name: "cli", root: path("packages/cli"), testTimeout: 30_000 } },
      {
        test: { name: "react", root: path("packages/react"), setupFiles: ["./tests/setup.ts"] },
      },
    ],
  },

  fmt: {},
  lint: {
    jsPlugins: [{ name: "vite-plus", specifier: "vite-plus/oxlint-plugin" }],
    rules: {
      "vite-plus/prefer-vite-plus-imports": "error",
      // Off, because every finding in this repository was an idiom that the code uses on purpose.
      "typescript/unbound-method": "off",
      "typescript/no-meaningless-void-operator": "off",
      "typescript/no-base-to-string": "off",
      "typescript/restrict-template-expressions": "off",
      "typescript/require-array-sort-compare": "off",
    },
    overrides: [
      {
        // These files declare what the type checker must accept and refuse, and use none of it.
        files: ["packages/ts/tests/types.ts", "packages/*/tests/*.test.{ts,tsx}"],
        rules: { "no-unused-vars": "off", "no-unused-expressions": "off" },
      },
      {
        // wasm-bindgen's classes, merged with the methods that the hand-written interfaces add to them.
        files: ["packages/core/src/wasm.d.ts"],
        rules: { "typescript/no-unsafe-declaration-merging": "off" },
      },
    ],
    options: { typeAware: true, typeCheck: true },
  },
});
