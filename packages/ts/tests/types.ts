// Checks what the TypeScript declarations accept and refuse. Nothing here runs.
// The file passes when the type checker finds no error. Each `@ts-expect-error` line marks code the
// compiler must refuse.
import type { Db, Found, SyncFile } from "../../core/src/wasm";

type Todo = {
  title: string;
  done: boolean;
  priority: 1 | 2 | 3;
  due?: string;
  listID: string | null;
  tags: string[];
};
interface List {
  name: string;
}
interface Folder {
  name: string;
  owner: { name: string; address?: { city: string } | null };
  files: { name: string; bytes: number }[];
  folders: Folder[];
  source: { kind: "upload"; device: string } | { kind: "link"; url: string };
}

declare const db: Db<{ todos: Todo; lists: List; folders: Folder }>;
declare const untyped: Db;

// A database's file is an OPFS handle, or any other object with the methods that `Db` calls on one.
declare const DbClass: typeof Db;
declare const handle: FileSystemSyncAccessHandle;
declare const file: SyncFile;
new DbClass<{ todos: Todo }>(handle, "laptop");
new DbClass<{ todos: Todo }>(file, "server");

const open: Found<Todo>[] = db.query("todos", {
  where: {
    done: false,
    listID: null,
    due: { gte: "2026-11-01", lt: "2026-12-01" },
    priority: { gte: 2 },
  },
  orderBy: { due: "desc" },
  limit: 25,
});
db.query("todos", { where: { any: [{ done: true }, { priority: 3 }] } });
db.query("lists");
db.query("todos", {
  orderBy: [{ priority: "desc" }, { due: "asc" }],
  limit: 25,
});
db.query("todos", {
  where: { priority: { not: 3, in: [1, 2] }, title: { startsWith: "Buy" }, done: { not: true } },
});
db.query("todos", { where: { title: { endsWith: "milk", includes: "y m" } } });
db.query("todos", {
  where: { listID: { in: ["inbox", null] }, due: { startsWith: "2026-11", gte: "2026-11-10" } },
});
db.query("todos", { where: { tags: { contains: "home" }, done: false } });
db.query("todos", {
  where: {
    done: false,
    any: [{ priority: 3 }, { all: [{ due: { lt: "2026-12-01" } }, { listID: null }] }],
  },
});
db.count("todos", {
  where: {
    all: [
      { any: [{ priority: 1 }, { done: true }] },
      { any: [{ tags: { contains: "home" } }, { listID: "inbox" }] },
    ],
  },
});
untyped.query("anything", { where: { any: [{ rank: 2 }, { at: { lt: 3 } }] } });
(db as unknown as Db).query("anything", { where: { tags: { contains: "home" }, rank: 2 } });
db.query("folders", {
  where: {
    owner: { where: { name: "Ada", address: { where: { city: { startsWith: "B" } } } } },
    files: { contains: { name: "a.txt", bytes: { gte: 10 } } },
    folders: { contains: { folders: { contains: { name: "Deep" } } } },
  },
});
db.query("folders", {
  where: { source: { where: { kind: "link", url: { startsWith: "https" } } } },
});
untyped.query("anything", { where: { at: { where: { x: 1 } }, tags: { contains: { y: 2 } } } });
const total: number = db.count("todos", {
  where: { done: false },
  orderBy: { due: "asc" },
  offset: 50,
  limit: 25,
});
const names: string[] = db.collections();
const writer: string | undefined = db.stamps("todos", "t1")?.title?.device;
const gone: string[] = db.deletedIds("todos", 25);
const bytes: Uint8Array = db.toBytes();
db.insert("lists", "inbox", { name: "Inbox" });
db.update("todos", "t1", { done: true });

// @ts-expect-error copies merge through `sync`, and writes go together in a transaction
db.merge([{ collection: "todos", id: "t1", record: "deleted" }]);
// @ts-expect-error the same
db.write([{ op: "update", collection: "todos", id: "t1", values: { priority: 1 } }]);

const title: string | undefined = db.transaction((tx) => {
  tx.update("todos", "t1", { done: true });
  return tx.get("todos", "t1")?.title;
});

// @ts-expect-error a transaction's function must not be async
db.transaction(async (tx) => tx.get("todos", "t1"));

// @ts-expect-error a collection the schema does not have
db.query("todoz");
// @ts-expect-error a field the collection does not have
db.query("todos", { where: { finished: true } });
// @ts-expect-error a value of another type than the field's
db.query("todos", { where: { done: "yes" } });
// @ts-expect-error a value outside the field's union
db.query("todos", { where: { priority: 4 } });
// @ts-expect-error a range on a field that holds neither strings nor numbers
db.query("todos", { where: { done: { gt: false } } });
// @ts-expect-error a range bound of another type than the field's
db.query("todos", { where: { due: { lt: 20261201 } } });
// @ts-expect-error a part of a field that holds no strings
db.query("todos", { where: { priority: { startsWith: "1" } } });
// @ts-expect-error the same, for the text a field ends with
db.query("todos", { where: { priority: { endsWith: "1" } } });
// @ts-expect-error the same, for the text it includes (an array takes `contains`, not `includes`)
db.query("todos", { where: { tags: { includes: "home" } } });
// @ts-expect-error a list holding a value of another type than the field's
db.query("todos", { where: { title: { in: ["Ship", 2] } } });
// @ts-expect-error a value to differ from of another type than the field's
db.query("todos", { where: { done: { not: "yes" } } });
// @ts-expect-error an operator that does not exist
db.query("todos", { where: { due: { before: "2026-12-01" } } });
// @ts-expect-error a condition on a field that holds no scalar
db.query("todos", { where: { tags: "home" } });
// @ts-expect-error an array asked for a value of another type than its elements'
db.query("todos", { where: { tags: { contains: 1 } } });
// @ts-expect-error a field that holds no array asked what it contains
db.query("todos", { where: { title: { contains: "Buy" } } });
// @ts-expect-error an array put to a test other than contains
db.query("todos", { where: { tags: { not: "home" } } });
// @ts-expect-error a condition on an object without `where`
db.query("folders", { where: { owner: { name: "Ada" } } });
// @ts-expect-error a field that the object does not have
db.query("folders", { where: { owner: { where: { age: 36 } } } });
// @ts-expect-error a value of another type than the field's, two objects down
db.query("folders", { where: { owner: { where: { address: { where: { city: 1 } } } } } });
// @ts-expect-error a value of another type than the field's, in an array's objects
db.query("folders", { where: { files: { contains: { bytes: "10" } } } });
// @ts-expect-error an array of strings asked for an object
db.query("todos", { where: { tags: { contains: { name: "home" } } } });
// @ts-expect-error a field that holds no object
db.query("todos", { where: { title: { where: { name: "Buy" } } } });
// @ts-expect-error ordering by a field that holds an object
db.query("folders", { orderBy: { owner: "asc" } });
// @ts-expect-error a field the collection does not have, nested in an any
db.query("todos", { where: { any: [{ done: true }, { finished: true }] } });
// @ts-expect-error a value of another type than the field's, nested in an all
db.query("todos", { where: { all: [{ any: [{ priority: 4 }] }] } });
// @ts-expect-error an any holding a where rather than an array of them
db.query("todos", { where: { any: { done: true } } });
// @ts-expect-error an array of wheres, which only any and all take
db.query("todos", { where: [{ done: true }, { priority: 3 }] });
// @ts-expect-error an order that names two fields
db.query("todos", { orderBy: { priority: "desc", due: "asc" } });
// @ts-expect-error an order that names its field under `field`
db.query("todos", { orderBy: { field: "due" } });
// @ts-expect-error ordering by a field that holds no scalar
db.query("todos", { orderBy: { tags: "asc" } });
// @ts-expect-error the same, among several
db.query("todos", { orderBy: [{ title: "asc" }, { tags: "asc" }] });
// @ts-expect-error a direction that does not exist
db.query("todos", { orderBy: { title: "down" } });
// @ts-expect-error an option that does not exist
db.query("todos", { skip: 10 });
// @ts-expect-error another collection's field
db.query("lists", { where: { done: true } });
// @ts-expect-error an insert missing a required field
db.insert("lists", "inbox", {});
// @ts-expect-error an update of the wrong type
db.update("todos", "t1", { done: 1 });
db.transaction((tx) => {
  // @ts-expect-error the same checks apply on a transaction
  tx.query("todos", { where: { done: 1 } });
  // @ts-expect-error values that belong to another collection
  tx.insert("lists", "l1", { title: "x" });
});

// Without a schema, a record holds anything JSON can.
untyped.insert("anything", "a1", { any: ["field"], at: { all: 1 } });
untyped.query("anything", { where: { any: { gt: 1 } }, orderBy: { at: "asc" } });

export { open, title };

const syncer = db.startSync();
const step: { same?: boolean } = db.syncStep(syncer, db.answerSync(syncer.request()));
void step;
db.answerSync({
  v: 3,
  ranges: [["todos/", null, null]],
  want: [["todos/t1"], ["todos/t2", ["title"]]],
});
db.answerSync({ v: 3, changes: [] });
// @ts-expect-error a request says its version
db.answerSync({ changes: [] });
// @ts-expect-error a request has no such part
db.answerSync({ device: "laptop" });

// @ts-expect-error a file must have all five methods
new DbClass({ read: () => 0, write: () => 0 }, "server");
