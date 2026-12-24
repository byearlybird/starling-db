// The landing page's hero shows the region in this file. `bun run --filter docs check` checks its types.
type Todo = { title: string; done: boolean };

// #region hero
import { open } from "@starlingdb/core";
import { httpExchange } from "@starlingdb/core/http";

const db = await open<{ todos: Todo }>("app.starling", { device: "laptop" });
await db.insert("todos", "t1", { title: "Buy milk", done: false });

// Merges with the server's copy. You can safely repeat or interrupt it.
await db.sync(httpExchange("/api/sync"));
// #endregion
