// One "tab" of tests/tabs.html. It opens the shared database and does what the page asks.
import { open, opfs } from "../dist/index.js";

let shared;

const actions = {
  open: async ({ name }) => void (shared = await open(name, { device: "browser" })),
  insert: ({ id, values }) => shared.use((db) => db.insert("counters", id, values)),
  get: ({ id }) => shared.use((db) => db.get("counters", id)),
  // Read, then write what was read plus one. A write is lost if another tab's write could come between.
  addOne: ({ id }) =>
    shared.use((db) =>
      db.transaction((tx) =>
        tx.update("counters", id, { count: tx.get("counters", id).count + 1 }),
      ),
    ),
  close: () => shared.close(),
  list: () => opfs().list(),
  remove: ({ name }) => opfs().remove(name),
};

onmessage = async ({ data: { callId, action, ...args } }) => {
  try {
    postMessage({ callId, value: await actions[action](args) });
  } catch (error) {
    postMessage({ callId, error: String(error.message ?? error) });
  }
};
