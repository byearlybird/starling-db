// The "End-to-end encryption" guide shows the regions of this file. `pnpm --filter docs check` checks their types.
import { generateSecret, open, sealed } from "@starlingdb/core";
import { httpExchange } from "@starlingdb/core/http";

type Todo = { title: string; done: boolean };
declare const device: string;

// #region sealed
// 32 bytes. Share it between the user's devices. Never send it to the server.
const secret = generateSecret();

const db = await sealed(
  await open<{ todos: Todo }>("app.starling", device), // records in plain text, for queries
  await open("app.sealed", device), // the same records, sealed. This copy syncs.
  secret,
);

await db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
await db.sync(httpExchange("https://example.com/sync")); // the same server as without encryption
// #endregion
