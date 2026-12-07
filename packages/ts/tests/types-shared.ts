// Checks the types of the main entry. Nothing here runs. `tsc` passes it when it finds no error.
// Each `@ts-expect-error` line marks code the compiler must refuse.
import { generateSecret, open, openInMemory } from "../src/index";
import type {
  Conflict,
  Json,
  Merged,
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

// ---- `SharedDb` has every call of `Db`, except the three that take a second open database ----

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
const everyCall: Same<
  keyof SharedDb,
  Exclude<keyof Db, "mergeFrom" | "diff" | "conflicts"> | "sync"
> = true;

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
  secret: generateSecret(),
});
void openInMemory<Schema>({ device: "test", bytes: new Uint8Array(0) });
// @ts-expect-error the device name is required
void open<Schema>("app.starling", {});
// @ts-expect-error the device name goes in the options
void open<Schema>("app.starling", "laptop");
// @ts-expect-error the same, in memory
void openInMemory<Schema>("laptop");
void sealed.then((db) => {
  // @ts-expect-error a sealed database leaves out the separate sync steps
  void db.askSync();
  return db.sync(httpExchange("/sync", async () => ({ Authorization: "Bearer token" })));
});

// ---- the types an app needs to name what it passes and gets ----

export type Named = [
  Conflict,
  Json,
  Merged,
  Order<Todo>,
  RecordChange,
  RecordDiff,
  Scalar,
  ScalarField<Todo>,
  Untyped,
];
export { everyCall, found, deleted, plain };
