// The landing page's hero shows the region in this file. `bun lint` checks its types.
import type { Exchange } from "@byearlybird/starling-db";

type Todo = { title: string; done: boolean };
declare const sendToServer: Exchange;

// #region hero
import { open, sync } from "@byearlybird/starling-db";

const shared = await open<{ todos: Todo }>("app.starling");
await shared.use((db) => db.insert("todos", "t1", { title: "Buy milk", done: false }));

// Merges with the server's copy. You can safely repeat or interrupt it.
await sync(shared, sendToServer);
// #endregion
