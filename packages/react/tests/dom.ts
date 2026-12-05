// A DOM for React to render into, in Bun. starlingdb loads its WebAssembly first, with Bun's own
// fetch and Response: happy-dom's replace both, and can't load it.
import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { openInMemory } from "@starlingdb/core";

await (await openInMemory("warm-up")).close();
GlobalRegistrator.register();
(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
