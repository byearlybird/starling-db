// Checks the types of the main entry. Nothing here runs. `tsc` passes it when it finds no error.
// Each `@ts-expect-error` line marks code the compiler must refuse.
import { generateSecret, importSecret, open, openInMemory } from "../src/index";
import type {
  Conflict,
  Json,
  Order,
  RecordChange,
  RecordDiff,
  Scalar,
  ScalarField,
  SealedDb,
  SharedDb,
  Untyped,
} from "../src/index";
import { httpExchange } from "../src/http";
import type { Db } from "../../core/src/wasm";

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

// ---- `SharedDb` has every call of `Db`, except the two that take a second open database ----

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
const everyCall: Same<keyof SharedDb, Exclude<keyof Db, "diff" | "conflicts">> = true;

// Each call keeps the types of the same call on `Db`, and gives a promise of what that one returns.
declare const shared: SharedDb<Schema>;
const found: Promise<Todo | undefined> = shared.get("todos", "t1");
const deleted: Promise<number> = shared.deletedCount("todos");
// @ts-expect-error an insert missing a required field
void shared.insert("todos", "t1", { title: "Buy milk" });
// @ts-expect-error a collection that the schema lacks
void shared.get("lists", "l1");

// ---- opening ----

const plain: Promise<SharedDb<Schema>> = open<Schema>("app.starling", { device: "laptop" });
const sealed: Promise<SealedDb<Schema>> = open<Schema>("app.starling", {
  device: "laptop",
  secret: await importSecret(generateSecret()),
});
// @ts-expect-error a secret is a key from importSecret, not bytes
void open<Schema>("app.starling", { device: "laptop", secret: generateSecret() });
void openInMemory<Schema>({ device: "test", bytes: new Uint8Array(0) });
// @ts-expect-error the device name is required
void open<Schema>("app.starling", {});
// @ts-expect-error the device name goes in the options
void open<Schema>("app.starling", "laptop");
// @ts-expect-error the same, in memory
void openInMemory<Schema>("laptop");
void sealed.then((db) => {
  // @ts-expect-error a sealed database leaves out answerSync, which would skip the sealing
  void db.answerSync({ v: 1 });
  return db.sync(httpExchange("/sync", async () => ({ Authorization: "Bearer token" })));
});

// ---- a schema's records hold JSON ----

// @ts-expect-error a Date would be stored as a string, and read back as one
void openInMemory<{ events: { at: Date } }>({ device: "test" });
// @ts-expect-error a Set would be stored as {}
void openInMemory<{ todos: { tags: Set<string> } }>({ device: "test" });
// @ts-expect-error at any depth
void openInMemory<{ todos: { meta: { byId: Map<string, number> } } }>({ device: "test" });
interface Note {
  body: string;
  tags: readonly string[];
  meta?: { pinned: boolean | null };
  extra: unknown;
}
void openInMemory<{ notes: Note }>({ device: "test" });

// ---- one way to merge, and one way to write several records ----

// @ts-expect-error copies merge through `sync`
void shared.merge([]);
// @ts-expect-error several writes go in a transaction
void shared.write([]);
// @ts-expect-error the steps of a sync are internal
void shared.startSync();

// ---- a transaction's function must not be async ----

const counted: Promise<number> = shared.transaction((tx) => tx.count("todos"));
void shared.transaction((tx) => {
  tx.insert("todos", "t1", { title: "Buy milk", done: false });
});
// @ts-expect-error an async function
void shared.transaction(async (tx) => tx.count("todos"));

// ---- the types an app needs to name what it passes and gets ----

export type Named = [
  Conflict,
  Json,
  Order<Todo>,
  RecordChange,
  RecordDiff,
  Scalar,
  ScalarField<Todo>,
  Untyped,
];
export { everyCall, found, deleted, plain, counted };
