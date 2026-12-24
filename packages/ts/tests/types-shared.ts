// Checks the types of the main entry. Nothing here runs. `tsc` passes it when it finds no error.
// Each `@ts-expect-error` line marks code the compiler must refuse.
import { memory, open, sync } from "../src/index";
import type {
  HeldDb,
  Json,
  Order,
  Scalar,
  ScalarField,
  SharedDb,
  SyncRequest,
  Untyped,
} from "../src/index";
import { handleSync, httpExchange } from "../src/http";
import type { Db } from "../../core/src/wasm";

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

// ---- `use` lends a `Db`, and gives a promise of what its function returns ----

declare const shared: SharedDb<Schema>;
const found: Promise<Todo | undefined> = shared.use((db) => db.get("todos", "t1"));
const deleted: Promise<string[]> = shared.use((db) => db.deletedIds("todos"));
const done: Promise<boolean[]> = shared.use((db) => {
  db.insert("todos", "t1", { title: "Buy milk", done: false });
  return db.query("todos", { where: { done: true } }).map((todo) => todo.values.done);
});
// @ts-expect-error an insert missing a required field
void shared.use((db) => db.insert("todos", "t1", { title: "Buy milk" }));
// @ts-expect-error a collection that the schema lacks
void shared.use((db) => db.get("lists", "l1"));
// @ts-expect-error an async function
void shared.use(async (db) => db.count("todos"));
// @ts-expect-error `SharedDb` closes the file it opened
shared.use((db) => db.close());

// A function that takes a `HeldDb` takes a server's `Db` too.
declare const server: Db<Schema>;
const countOf = (db: HeldDb<Schema>) => db.count("todos");
const counts: [Promise<number>, number] = [shared.use(countOf), countOf(server)];

// ---- syncing ----

const exchange = (request: SyncRequest) => shared.use((db) => db.answerSync(request));
const same: Promise<boolean> = sync(server, exchange, {
  onChange: (changed) => void changed.map(({ collection, id }) => `${collection}/${id}`),
}).then((synced) => synced.same);
void handleSync(new Request("https://example.test/sync"), server);
// @ts-expect-error the exchange resolves to a reply
void sync(shared, async () => ({}));
// @ts-expect-error the `Db` that `use` lends is gone before the first answer
void shared.use((db) => void sync(db, exchange));

// ---- opening ----

const plain: Promise<SharedDb<Schema>> = open<Schema>("app.starling", { device: "laptop" });
void open<Schema>("test", { device: "test", adapter: memory({ test: new Uint8Array(0) }) });
void open<Schema>("app.starling");
void open<Schema>("app.starling", { adapter: memory() });
// @ts-expect-error the device name goes in the options
void open<Schema>("app.starling", "laptop");
void plain.then((shared) =>
  sync(
    shared,
    httpExchange("/sync", async () => ({ Authorization: "Bearer token" })),
  ),
);

// ---- a schema's records hold JSON ----

// @ts-expect-error a Date would be stored as a string, and read back as one
void open<{ events: { at: Date } }>("test", { device: "test" });
// @ts-expect-error a Set would be stored as {}
void open<{ todos: { tags: Set<string> } }>("test", { device: "test" });
// @ts-expect-error at any depth
void open<{ todos: { meta: { byId: Map<string, number> } } }>("test", { device: "test" });
interface Note {
  body: string;
  tags: readonly string[];
  meta?: { pinned: boolean | null };
  extra: unknown;
}
void open<{ notes: Note }>("test", { device: "test" });

// ---- the types an app needs to name what it passes and gets ----

export type Named = [Json, Order<Todo>, Scalar, ScalarField<Todo>, Untyped];
export { found, deleted, done, counts, same, plain };
