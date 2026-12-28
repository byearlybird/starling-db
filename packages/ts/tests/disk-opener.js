// A helper that tests/node.js runs many copies of at once. It opens the named file, keeps it open
// a moment, and reports whether it got the file.
// As a thread, it reports to the thread that started it. As a process, it prints the result.
import { isMainThread, parentPort, workerData } from "node:worker_threads";
import { diskFile } from "@byearlybird/starling-db/node";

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
