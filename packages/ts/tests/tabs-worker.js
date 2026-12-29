// One "tab" of tests/tabs.html. It does what the page asks with one database.
import { list, open, remove } from "../dist/web.js";

let db;

const actions = {
  open: async ({ name }) => void (db = await open(name, { device: "browser" })),
  insert: ({ id, values }) => db.insert("counters", id, values),
  get: ({ id }) => db.get("counters", id),
  close: () => db.close(),
  list,
  remove: ({ name }) => remove(name),
};

onmessage = async ({ data: { callId, action, ...args } }) => {
  try {
    postMessage({ callId, value: await actions[action](args) });
  } catch (error) {
    postMessage({ callId, error: error.code ?? String(error) });
  }
};
