// What tests/node.js runs many of at once: opens the file named, keeps it a moment, and says
// whether it got it. As a thread it reports to the thread that started it, as a process it prints.
import { isMainThread, parentPort, workerData } from "node:worker_threads";
import { diskFile } from "@starlingdb/core/node";

const [path, startAtMs, holdMs] = isMainThread ? process.argv.slice(2) : workerData;
const say = (message) => (isMainThread ? console.log(message) : parentPort.postMessage(message));

// Every opener waits for the same instant, so that they reach the lock together.
while (Date.now() < Number(startAtMs));
try {
  const file = diskFile(path);
  say("opened");
  setTimeout(() => file.close(), Number(holdMs));
} catch (error) {
  say(/is open in process|is being opened/.test(String(error)) ? "refused" : `failed: ${error}`);
}
