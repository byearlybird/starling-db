// The hooks in a real React tree, in StrictMode, on a client whose worker side runs in this
// process on databases in memory.
import { expect, test } from "bun:test";
import { Component, StrictMode, act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { Database } from "starlingdb-worker";
import { createClientInMemory } from "starlingdb-worker/memory";
import { createHooks, useQuery } from "../src/index.ts";

class Notes extends Database<{ notes: { text: string } }> {
  add(id: string, text: string) {
    this.tx.insert("notes", id, { text });
  }
  texts() {
    return this.tx.query("notes").map(({ values }) => values.text);
  }
}
const databases = { notes: Notes };

/** A client of its own for each test, its hooks, and each `open` the worker side was asked for, by file. */
function setup() {
  const client = createClientInMemory(databases, { open: { notes: (file: string) => ({ file }) } });
  const opens: string[] = [];
  const handles = new Set<unknown>();
  const open = client.open;
  client.open = (database, ...arg) => {
    // Counts a new handle only: a file that's open already gives the same one, without asking the worker.
    const db = open(database, ...arg);
    if (!handles.has(db)) opens.push(arg[0]);
    handles.add(db);
    return db;
  };
  const hooks = createHooks(client);
  /** A component that lists a file's notes. */
  function NoteList({ file }: { file: string }) {
    const db = hooks.useDatabase("notes", file);
    const texts = useQuery(db, (db) => db.texts());
    return <p>{texts === undefined ? "loading" : texts.join(",") || "empty"}</p>;
  }
  return { client, opens, NoteList, ...hooks };
}

/** Renders `ui` in StrictMode, which mounts every component twice in development, as React does. */
async function render(ui: ReactNode) {
  const container = document.createElement("div");
  const root = createRoot(container);
  await act(async () => root.render(<StrictMode>{ui}</StrictMode>));
  return { container, root };
}

/** Lets messages to and from the worker side, and the renders they cause, finish. */
async function settle() {
  for (let i = 0; i < 5; i++) await act(() => Bun.sleep(5));
}

test("a query shows what the database holds, and again after each change", async () => {
  const { client, NoteList } = setup();
  const { container } = await render(<NoteList file="list" />);
  await settle();
  expect(container.textContent).toBe("empty");
  await act(() => client.open("notes", "list").add("a", "Buy milk"));
  await settle();
  expect(container.textContent).toBe("Buy milk");
});

test("components that open one file share it, and it's opened once, StrictMode or not", async () => {
  const { client, opens, NoteList } = setup();
  const { container, root } = await render(
    <>
      <NoteList file="shared" />
      <NoteList file="shared" />
    </>,
  );
  await settle();
  expect(container.textContent).toBe("emptyempty");
  expect(opens).toEqual(["shared"]);
  await act(async () => root.unmount());
  await settle();
  // Closed once both unmounted: opening it again asks the worker side again.
  client.open("notes", "shared");
  await settle();
  expect(opens).toEqual(["shared", "shared"]);
});

test("the client opens the database a component has open, and removes its files", async () => {
  const { client, NoteList } = setup();
  const { container } = await render(<NoteList file="kept" />);
  await settle();
  const db = client.open("notes", "kept"); // the file the component has open: the same database
  await act(() => db.add("a", "One"));
  await settle();
  expect(container.textContent).toBe("One");
  await db.close();

  await client.remove("notes", "kept");
  expect(await client.open("notes", "kept").texts()).toEqual([]); // its files went
});

test("a query that fails is thrown to the error boundary", async () => {
  const { useDatabase } = setup();
  class Boundary extends Component<{ children: ReactNode }, { message?: string }> {
    state: { message?: string } = {};
    static getDerivedStateFromError(error: Error) {
      return { message: error.message };
    }
    render() {
      return this.state.message ? <p>failed: {this.state.message}</p> : this.props.children;
    }
  }
  function Fails() {
    const db = useDatabase("notes", "fails");
    useQuery(db, async () => {
      throw new Error("no such thing");
    });
    return <p>loading</p>;
  }
  const original = console.error;
  console.error = () => {};
  try {
    const { container } = await render(
      <Boundary>
        <Fails />
      </Boundary>,
    );
    await settle();
    expect(container.textContent).toBe("failed: no such thing");
  } finally {
    console.error = original;
  }
});

test("useSyncStatus, with no database, is the client's", async () => {
  const { useSyncStatus } = setup();
  function Status() {
    return <p>{useSyncStatus()}</p>;
  }
  const { container } = await render(<Status />);
  expect(container.textContent).toBe("synced");
});

test("a query's source can be the client, for a change to any database", async () => {
  const { client } = setup();
  const db = client.open("notes", "counted");
  function Count() {
    const count = useQuery(client, () => db.texts().then((texts) => texts.length));
    return <p>{count ?? "loading"}</p>;
  }
  const { container } = await render(<Count />);
  await settle();
  expect(container.textContent).toBe("0");
  await act(() => db.add("a", "One"));
  await settle();
  expect(container.textContent).toBe("1");
});

test("useDatabases opens one database per item, and closes one that leaves the list", async () => {
  const { client, opens, useDatabases } = setup();
  function Lists({ files }: { files: string[] }) {
    const dbs = useDatabases("notes", files);
    const ready = dbs.every((db) => db !== undefined);
    const counts = useQuery(client, async () => (ready ? Promise.all(dbs.map((db) => db!.texts())) : undefined), [files.join(), ready]);
    return <p>{counts ? counts.map((texts) => texts.length).join(",") : "loading"}</p>;
  }
  const b = client.open("notes", "b");
  await act(() => b.add("x", "One"));
  await b.close();
  opens.length = 0;
  const { container, root } = await render(<Lists files={["a", "b"]} />);
  await settle();
  expect(container.textContent).toBe("0,1");
  await act(async () => root.render(<StrictMode><Lists files={["b", "c"]} /></StrictMode>));
  await settle();
  expect(container.textContent).toBe("1,0");
  // "b" stayed open across the change; "a" was closed.
  expect(opens.filter((file) => file === "b").length).toBe(1);
  expect(opens).toContain("c");
});

test("useSyncStatus, given a database, is that database's", async () => {
  const { useDatabase, useSyncStatus } = setup();
  function Status() {
    const db = useDatabase("notes", "local");
    return <p>{String(useSyncStatus(db))}</p>;
  }
  const { container } = await render(<Status />);
  await settle();
  expect(container.textContent).toBe("undefined"); // it doesn't sync
});

// Type tests: what each hook takes comes from the database's opener.
function _types() {
  const { useDatabase, useDatabases } = setup();
  useDatabase("notes", "a");
  // @ts-expect-error the opener takes a file name
  useDatabase("notes");
  // @ts-expect-error the opener takes a string
  useDatabase("notes", 1);
  // @ts-expect-error no database is called that
  useDatabase("other", "a");
  // @ts-expect-error each item is the opener's argument
  useDatabases("notes", [["a"]]);
}
void _types;
