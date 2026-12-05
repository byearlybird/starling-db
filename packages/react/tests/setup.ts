// A DOM for React to render into. starlingdb loads its WebAssembly from disk first, with Node's own
// URL: happy-dom replaces it, and reading the file then fails. The default entry would fetch the
// file, which Node cannot do.
import "@starlingdb/core/node";
import { GlobalRegistrator } from "@happy-dom/global-registrator";

GlobalRegistrator.register();
(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
