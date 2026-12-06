// A DOM for React to render into.
// starlingdb must load its WebAssembly from disk first, while Node's own URL is still in place.
// happy-dom replaces URL, and reading the file then fails.
// The default entry would fetch the file, which Node cannot do.
import "@starlingdb/core/node";
import { GlobalRegistrator } from "@happy-dom/global-registrator";

GlobalRegistrator.register();
(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
