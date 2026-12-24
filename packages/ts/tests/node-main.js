// Tests the main entry under Node with nothing else imported. `@starlingdb/core/node` sets up the
// WebAssembly on import, so a test that imports it cannot tell whether the main entry does too.
import assert from "node:assert/strict";
import { memory, open } from "@starlingdb/core";

const laptop = await open("laptop", { device: "laptop", adapter: memory() });
await laptop.use((db) => db.insert("todos", "a", { title: "Buy milk", done: false }));
assert.equal(await laptop.use((db) => db.count("todos")), 1);

console.log(`node ${process.version}, main entry: passed`);
