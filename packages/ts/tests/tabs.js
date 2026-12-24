// Runs tests/tabs.html in headless Chromium, and fails unless its last line reads "passed".
//
//   node tests/tabs.js        (after `bun run build`)
//
// CHROMIUM_PATH, if set, names the Chromium to run. Otherwise Playwright's own is used.
import { chromium } from "playwright";
import { serve } from "./serve.js";

const { origin, close } = await serve();
const url = `${origin}/packages/ts/tests/tabs.html`;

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
  close();
}
if (last !== "passed") {
  console.error(`tabs.html did not pass: ${last}`);
  process.exit(1);
}
