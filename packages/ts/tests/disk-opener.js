// A helper that tests/node.js runs many copies of at once. It opens the named file, keeps it open
// a moment, and prints whether it got the file.
import { open } from "@byearlybird/starling-db/node";

const [path, startAtMs, holdMs] = process.argv.slice(2);

// Every opener waits for the same instant, so that they reach the lock together.
while (Date.now() < Number(startAtMs));
try {
  const db = open(path);
  console.log("opened");
  setTimeout(() => db.close(), Number(holdMs));
} catch (error) {
  console.log(
    /is open in process|is being opened/.test(String(error)) ? "refused" : `failed: ${error}`,
  );
}
