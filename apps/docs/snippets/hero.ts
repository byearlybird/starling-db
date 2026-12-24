// The landing page's hero shows the region in this file. `bun run --filter docs check` checks its types.
type Todo = { title: string; done: boolean };

// #region hero
import { open, sync } from "@starlingdb/core";
import { httpExchange } from "@starlingdb/core/http";

const shared = await open<{ todos: Todo }>("app.starling", { device: "laptop" });
await shared.use((db) => db.insert("todos", "t1", { title: "Buy milk", done: false }));

// Merges with the server's copy. You can safely repeat or interrupt it.
await sync(shared, httpExchange("/api/sync"));
// #endregion
