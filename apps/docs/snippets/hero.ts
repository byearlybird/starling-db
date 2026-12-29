// The landing page's hero shows the region in this file. `bun lint` checks its types.
import type { Exchange } from "@byearlybird/starling-db";

type Todo = { title: string; done: boolean };
declare const sendToServer: Exchange;

// #region hero
import { sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/web";

const db = await open<{ todos: Todo }>("app.starling");
db.insert("todos", "t1", { title: "Buy milk", done: false });

// Merges with the server's copy. You can safely repeat or interrupt it.
await sync(db, sendToServer);
// #endregion
