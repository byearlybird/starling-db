// Tests the main entry under Node with nothing else imported. `@starlingdb/core/node` sets up the
// WebAssembly on import, so a test that imports it cannot tell whether the main entry does too.
import assert from "node:assert/strict";
import { generateSecret, openInMemory, sealed } from "@starlingdb/core";

const laptop = await openInMemory("laptop");
await laptop.insert("todos", "a", { title: "Buy milk", done: false });
assert.equal(await laptop.count("todos"), 1);

const db = await sealed(await openInMemory("phone"), await openInMemory("phone"), generateSecret());
await db.insert("todos", "b", { title: "Call home", done: true });
assert.deepEqual(await db.get("todos", "b"), { done: true, title: "Call home" });

console.log(`node ${process.version}, main entry: passed`);
