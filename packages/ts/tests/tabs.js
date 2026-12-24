// Runs tests/tabs.html in headless Chromium, and fails unless its last line reads "passed".
// It serves the repository's root, as the page's own instructions do with python's server.
//
//   node tests/tabs.js        (after `bun run build`)
//
// CHROMIUM_PATH, if set, names the Chromium to run. Otherwise Playwright's own is used.
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = fileURLToPath(new URL("../../..", import.meta.url));
const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};

const server = createServer(async (request, response) => {
  const path = normalize(join(root, decodeURIComponent(new URL(request.url, "http://x").pathname)));
  if (!path.startsWith(root)) return void response.writeHead(403).end();
  try {
    const body = await readFile(path);
    response.writeHead(200, { "Content-Type": types[extname(path)] ?? "application/octet-stream" });
    response.end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((listening) => server.listen(0, "127.0.0.1", listening));
const url = `http://127.0.0.1:${server.address().port}/packages/ts/tests/tabs.html`;

const browser = await chromium.launch(
  process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {},
);
let last = "";
try {
  const page = await browser.newPage();
  page.on("pageerror", (error) => console.error(`page error: ${error.message}`));
  await page.goto(url);
  // The page takes a few seconds: it waits out a tab that holds the file.
  await page.waitForFunction(
    () => /^(passed|FAILED|a worker failed)/m.test(document.querySelector("#log").textContent),
    undefined,
    { timeout: 60_000 },
  );
  const log = await page.textContent("#log");
  console.log(log);
  last = log.trim().split("\n").at(-1);
} finally {
  await browser.close();
  server.close();
}
if (last !== "passed") {
  console.error(`tabs.html did not pass: ${last}`);
  process.exit(1);
}
