// Does the work that run.js times, on both databases.
//
// SQLite holds the records as an app without StarlingDB might: one table of JSON text, keyed by
// collection and ID, which queries read with SQLite's JSON functions. It runs with its defaults: a
// rollback journal, synchronous=FULL and its own size of cache. Both sides return parsed objects.
// Each query's results are compared before it is timed.
import { open } from "../dist/index.js";

const RUNS = 15;
const GETS = 10_000;
const WRITES = 1000;

let seed = 1;
const random = (below) => (seed = (seed * 48271) % 2147483647) % below;
const pad = (number, digits) => String(number).padStart(digits, "0");
const idOf = (number) => pad(number, 7);
const recordOf = (number) => ({
  title: `Todo ${number}`,
  list: `list-${pad(random(20), 2)}`,
  done: random(4) === 0,
  createdAt: 1_700_000_000_000 + random(1_000_000_000),
  body: "x".repeat(60),
});

/** Opens a database, and gives what the benchmark does with one. */
async function starlingDb(name) {
  const shared = await open(name);
  // An app must not keep `db` after `use`, because another tab may take the file. No other tab is here.
  const db = await shared.use((db) => db);
  const query = (options) => () => db.query("todos", options);
  return {
    transaction: (run) => db.transaction((tx) => run((id, todo) => tx.insert("todos", id, todo))),
    every: query({}),
    list: query({ where: { list: "list-07" } }),
    newest: query({ orderBy: { createdAt: "desc" }, limit: 25 }),
    get: (id) => db.get("todos", id),
    insert: (id, todo) => db.insert("todos", id, todo),
    update: (id, title) => db.update("todos", id, { title, done: true }),
    delete: (id) => db.delete("todos", id),
  };
}

function sqlite(pool, name) {
  const db = new pool.OpfsSAHPoolDb(`/${name}`);
  db.exec(
    `CREATE TABLE records (collection TEXT NOT NULL, id TEXT NOT NULL, value TEXT NOT NULL,
       PRIMARY KEY (collection, id)) STRICT, WITHOUT ROWID`,
  );
  const write = (sql) => {
    const statement = db.prepare(sql);
    return (...values) => void statement.bind(values).stepReset();
  };
  const query = (rest, ...values) => {
    const statement = db.prepare(
      `SELECT id, value FROM records WHERE collection = 'todos' ${rest}`,
    );
    return () => {
      if (values.length > 0) statement.bind(values);
      const found = [];
      while (statement.step()) {
        found.push({ id: statement.getString(0), values: JSON.parse(statement.getString(1)) });
      }
      statement.reset();
      return found;
    };
  };
  const one = db.prepare("SELECT value FROM records WHERE collection = 'todos' AND id = ?");
  const insert = write("INSERT INTO records VALUES ('todos', ?, ?)");
  return {
    transaction: (run) => db.transaction(() => run((id, todo) => insert(id, JSON.stringify(todo)))),
    every: query("ORDER BY id"),
    list: query("AND json_extract(value, '$.list') = ? ORDER BY id", "list-07"),
    newest: query("ORDER BY json_extract(value, '$.createdAt') DESC, id DESC LIMIT 25"),
    get: (id) => {
      one.bind([id]).step();
      const values = JSON.parse(one.getString(0));
      one.reset();
      return values;
    },
    insert: (id, todo) => insert(id, JSON.stringify(todo)),
    update: write(
      `UPDATE records SET value = json_set(value, '$.title', ?2, '$.done', json('true'))
       WHERE collection = 'todos' AND id = ?1`,
    ),
    delete: write("DELETE FROM records WHERE collection = 'todos' AND id = ?"),
  };
}

function once(run) {
  const start = performance.now();
  run();
  return performance.now() - start;
}

const median = (run) =>
  Array.from({ length: RUNS }, () => once(run)).sort((a, b) => a - b)[RUNS >> 1];

/** JSON with its keys in order, because each database gives them in an order of its own. */
const canonical = (value) =>
  JSON.stringify(value, (_, inner) =>
    inner && typeof inner === "object" && !Array.isArray(inner)
      ? Object.fromEntries(Object.entries(inner).sort(([a], [b]) => (a < b ? -1 : 1)))
      : inner,
  );

const print = (line) => postMessage({ line });
const number = (value) => value.toLocaleString("en-US");

async function bench({ count, sqliteUrl }) {
  const { default: init } = await import(sqliteUrl);
  const pool = await (await init()).installOpfsSAHPoolVfs({});
  const row = (what, times) => {
    const [ours, theirs] = times.map(
      (ms) => `${ms < 10 ? ms.toFixed(1) : number(Math.round(ms))} ms`,
    );
    print(`| ${what} | ${ours} | ${theirs} |`);
  };
  const load = (records) => (db) =>
    once(() => db.transaction((insert) => records.forEach(([id, todo]) => insert(id, todo))));

  const sides = [await starlingDb("main"), sqlite(pool, "main")];
  const records = Array.from({ length: count }, (_, i) => [idOf(i), recordOf(i)]);
  print(`| ${number(count)} records | StarlingDB | SQLite |`);
  print("| --- | ---: | ---: |");
  row(`Load ${number(count)} in one commit, in order of ID`, sides.map(load(records)));

  const shuffled = Array.from({ length: count }, (_, i) => [crypto.randomUUID(), recordOf(i)]);
  row(
    `Load ${number(count)} in one commit, with random IDs`,
    [await starlingDb("random"), sqlite(pool, "random")].map(load(shuffled)),
  );

  for (const [what, name] of [
    ["Every record", "every"],
    ["One list (1 in 20)", "list"],
    ["Newest 25", "newest"],
  ]) {
    const [ours, theirs] = sides.map((db) => canonical(db[name]()));
    if (ours !== theirs) throw new Error(`${what}: the two disagree`);
    row(
      what,
      sides.map((db) => median(db[name])),
    );
  }
  const ids = Array.from({ length: GETS }, () => idOf(random(count)));
  row(
    `${number(GETS)} gets by ID`,
    sides.map((db) => median(() => ids.forEach(db.get))),
  );

  // Timed once, because another run would write other records.
  const added = shuffled.slice(0, WRITES);
  const each = (run) =>
    sides.map((db) => once(() => added.forEach((entry, i) => run(db, entry, i))));
  row(
    `${number(WRITES)} inserts, a commit each`,
    each((db, [id, todo]) => db.insert(id, todo)),
  );
  row(
    `${number(WRITES)} updates of two fields, a commit each`,
    each((db, _, i) => db.update(ids[i], `Renamed ${i}`)),
  );
  row(
    `${number(WRITES)} deletes, a commit each`,
    each((db, [id]) => db.delete(id)),
  );
  if (canonical(sides[0].every()) !== canonical(sides[1].every())) {
    throw new Error("the two hold different records after the writes");
  }
}

onmessage = ({ data }) =>
  bench(data).then(
    () => postMessage({}),
    (error) => postMessage({ error: String(error.stack ?? error) }),
  );
