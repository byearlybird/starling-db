// Tests the main entry under Node with nothing else imported. `@byearlybird/starling-db/node` sets up the
// WebAssembly on import, so a test that imports it cannot tell whether the main entry does too.
import assert from "node:assert/strict";
import { openMemory } from "@byearlybird/starling-db";

const laptop = await openMemory({ device: "laptop" });
laptop.insert("todos", "a", { title: "Buy milk", done: false });
assert.equal(laptop.count("todos"), 1);

console.log(`node ${process.version}, main entry: passed`);
