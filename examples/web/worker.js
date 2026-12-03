// The API from JavaScript, in a dedicated worker, on files in the origin private file system.
// Build the package first (see the README), then serve the repository and open examples/web/.
import init, { Db } from "../../packages/ts/dist/starlingdb.js";

const log = (label, value) => postMessage(value === undefined ? label : `${label}: ${JSON.stringify(value)}`);

const directory = await navigator.storage.getDirectory();

/** Each copy of the data is one OPFS file, opened under a device name that is unique to it. */
async function open(name, device) {
  const file = await directory.getFileHandle(name, { create: true });
  return new Db(await file.createSyncAccessHandle(), device);
}

try {
  await init();
  // Start from nothing each time, so the page can be reloaded.
  for (const name of ["laptop.starling", "phone.starling"]) await directory.removeEntry(name).catch(() => {});

  let laptop = await open("laptop.starling", "laptop");
  const phone = await open("phone.starling", "phone");

  // ---- writes: each call is one commit; `write` takes many as one, for loading in bulk ----
  laptop.write([
    { op: "insert", collection: "todos", id: "t1", values: { title: "Buy milk", list: "home", done: false, due: "2026-12-01" } },
    { op: "insert", collection: "todos", id: "t2", values: { title: "Ship the release", list: "work", done: false, due: "2026-11-28" } },
    { op: "insert", collection: "todos", id: "t3", values: { title: "Book flights", list: "home", done: true, due: "2026-11-20" } },
  ]);
  laptop.update("todos", "t2", { due: "2026-11-30" });

  // ---- transactions: reads and writes in one commit, or none of it if the function throws ----
  const toggled = laptop.transaction((tx) => {
    const todo = tx.get("todos", "t3");
    tx.update("todos", "t3", { done: !todo.done });
    tx.update("todos", "t3", { done: !tx.get("todos", "t3").done }); // reads see earlier writes
    return tx.get("todos", "t3").done;
  });
  log("t3 done, toggled twice in one commit", toggled);
  try {
    laptop.transaction((tx) => {
      tx.delete("todos", "t1");
      throw new Error("changed my mind");
    });
  } catch (error) {
    log(`threw "${error.message}", t1 is still`, laptop.state("todos", "t1").kind);
  }

  // ---- queries ----
  const titles = (found) => found.map((record) => record.values.title);
  log("open at home", titles(laptop.query("todos", { where: { list: "home", done: false } })));
  log(
    "due soon or done at home",
    titles(
      laptop.query("todos", {
        where: [
          { done: false, due: { gte: "2026-11-27", lt: "2026-12-01" } },
          { list: "home", done: true },
        ],
        orderBy: { field: "due", direction: "desc" },
        limit: 10,
      }),
    ),
  );
  log("open todos by list", [...laptop.countBy("todos", "list", { done: false })]);
  log("t1", laptop.get("todos", "t1"));

  // ---- merging: two databases in one worker ----
  phone.mergeFrom(laptop);
  laptop.update("todos", "t1", { title: "Buy oat milk" });
  laptop.delete("todos", "t3");
  phone.update("todos", "t1", { done: true });
  phone.update("todos", "t3", { title: "Book trains" });
  laptop.mergeFrom(phone);
  log("the merge changed", phone.mergeFrom(laptop)); // what to read again on the phone
  log("t1 after merging", phone.get("todos", "t1"));
  log("t3 after merging", phone.state("todos", "t3"));
  log("roots equal", phone.root() === laptop.root());

  // ---- syncing across the network: requests and answers are plain JSON ----
  laptop.insert("todos", "t4", { title: "Call Sam", list: "home", done: false });
  const overTheNetwork = (json) => JSON.parse(JSON.stringify(json));
  const session = phone.askSync();
  let request = session.request();
  for (;;) {
    log("the phone asks with", request);
    const reply = overTheNetwork(laptop.answerSync(overTheNetwork(request)));
    log("the laptop answers with", reply);
    // `next` is the next request while there is more to do, then "same" (or "differ": sync again).
    const { changed, next } = phone.finishSync(session, reply);
    log("this step changed", changed);
    if (typeof next === "string") break;
    request = next;
  }
  session.free();
  log("roots equal after syncing", phone.root() === laptop.root());

  // ---- the file outlives the handle: close, open again, read ----
  const rootBefore = laptop.root();
  laptop.close();
  laptop = await open("laptop.starling", "laptop");
  log("same root after reopening", laptop.root() === rootBefore);
  log("records after reopening", laptop.query("todos").length);

  // ---- a rough timing, on OPFS ----
  const count = 10_000;
  const writes = Array.from({ length: count }, (_, i) => ({
    op: "insert",
    collection: "notes",
    id: String(i).padStart(7, "0"),
    values: { title: `note ${i}`, list: `list-${String(i % 20).padStart(2, "0")}`, done: i % 4 === 0, createdAt: (i * 7919) % count },
  }));
  const time = (run) => {
    const start = performance.now();
    const result = run();
    return [`${(performance.now() - start).toFixed(2)} ms`, result];
  };
  log(`insert ${count} in one commit`, time(() => laptop.write(writes))[0]);
  log("one list, not done", time(() => laptop.query("notes", { where: { list: "list-07", done: false } }).length));
  log("newest 25", time(() => laptop.query("notes", { orderBy: { field: "createdAt", direction: "desc" }, limit: 25 }).length));
  log("first 25 by ID", time(() => laptop.query("notes", { limit: 25 }).length));
  const inLists = { list: { in: ["list-07", "list-08"] }, title: { startsWith: "note 1" }, done: { not: true } };
  log("third page of two lists", time(() => laptop.query("notes", { where: inLists, offset: 50, limit: 25 }).length));
  log("and how many in all", time(() => laptop.count("notes", { where: inLists })));
  log("100 updates, a commit each", time(() => { for (let i = 0; i < 100; i++) laptop.update("notes", String(i * 97).padStart(7, "0"), { done: true }); })[0]);

  laptop.close();
  phone.close();
  log("done");
} catch (error) {
  log(`FAILED: ${error.message}`);
}
