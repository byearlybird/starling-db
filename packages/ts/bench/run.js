// The same records and the same work on StarlingDB and on SQLite, timed in Chromium:
//
//   node bench/run.js [records]        (after `bun run build`)
//
// Both are WebAssembly in a worker, and both keep their file on the disk, in the browser's OPFS.
// worker.js does the work. This file starts the browser and prints the table.
//
// CHROMIUM_PATH, if set, names the Chromium to run. Otherwise Playwright's own is used.
import { mkdtemp, rm } from "node:fs/promises";
import { cpus, tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright";
import { serve } from "../tests/serve.js";

const count = Number(process.argv[2] ?? 100_000);
if (!Number.isInteger(count) || count < 1000) throw new Error("records must be 1000 or more");

const { origin, close } = await serve();
// The build for browsers. Node would resolve the package to its own.
const sqlite = "packages/ts/node_modules/@sqlite.org/sqlite-wasm/dist/index.mjs";
// A profile of its own, because a page in a private window keeps its files in memory.
const profile = await mkdtemp(join(tmpdir(), "starling-db-bench-"));
const context = await chromium.launchPersistentContext(
  profile,
  process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {},
);
try {
  const page = await context.newPage();
  await page.route(`${origin}/`, (route) => route.fulfill({ contentType: "text/html", body: "" }));
  await page.goto(`${origin}/`);
  await page.exposeFunction("print", (line) => console.log(line));
  console.log(`${cpus()[0].model}, Chromium ${context.browser()?.version() ?? ""}\n`);
  await page.evaluate(
    (options) =>
      new Promise((done, failed) => {
        const worker = new Worker("/packages/ts/bench/worker.js", { type: "module" });
        worker.onerror = (event) => failed(new Error(event.message || "the worker did not load"));
        worker.onmessage = ({ data }) => {
          if (data.line !== undefined) void window.print(data.line);
          else if (data.error) failed(new Error(data.error));
          else done();
        };
        worker.postMessage(options);
      }),
    { count, sqliteUrl: `/${sqlite}` },
  );
} finally {
  await context.close();
  close();
  await rm(profile, { recursive: true, force: true });
}
