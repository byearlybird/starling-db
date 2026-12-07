// One "tab" of tests/tabs.html. It opens the shared database and does what the page asks.
import { open } from "../dist/index.js";

let db;

const actions = {
  open: async ({ name }) => void (db = await open(name, { device: "browser" })),
  insert: ({ id, values }) => db.insert("counters", id, values),
  get: ({ id }) => db.get("counters", id),
  // Read, then write what was read plus one. A write is lost if another tab's write could come between.
  addOne: ({ id }) =>
    db.transaction((tx) => tx.update("counters", id, { count: tx.get("counters", id).count + 1 })),
  close: () => db.close(),
};

onmessage = async ({ data: { callId, action, ...args } }) => {
  try {
    postMessage({ callId, value: await actions[action](args) });
  } catch (error) {
    postMessage({ callId, error: String(error.message ?? error) });
  }
};
