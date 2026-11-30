// The landing page's demo: two StarlingDB databases in memory, standing in for two devices. They
// use memory rather than OPFS files, so a change to the alpha's file format cannot leave a visitor
// with files that no longer open. The page sends one request at a time and gets back what both
// hold. While "online", every request ends with the two exchanging their changes, as two devices
// would over a network.
import { openInMemory, type SharedDb } from "starlingdb";

export type Todo = { title: string; done: boolean; createdAtMs: number };
export type DeviceName = "laptop" | "phone";
export type DemoRequest =
  | { kind: "load" }
  | { kind: "add"; device: DeviceName; title: string }
  | { kind: "rename"; device: DeviceName; id: string; title: string }
  | { kind: "setDone"; device: DeviceName; id: string; done: boolean }
  | { kind: "delete"; device: DeviceName; id: string }
  | { kind: "setOnline"; online: boolean };
export type DeviceState = { todos: { id: string; values: Todo }[]; root: string | undefined };
export type DemoReply =
  | { kind: "state"; online: boolean; devices: Record<DeviceName, DeviceState> }
  | { kind: "failed"; message: string };

type Db = SharedDb<{ todos: Todo }>;

const opened: Promise<Record<DeviceName, Db>> = Promise.all([
  openInMemory<{ todos: Todo }>("laptop"),
  openInMemory<{ todos: Todo }>("phone"),
]).then(([laptop, phone]) => ({ laptop, phone }));

let online = true;

/** Each sends the other what it has written since they last met. */
async function sync(laptop: Db, phone: Db): Promise<void> {
  const fromLaptop = await laptop.changesSinceBookmark("phone");
  const fromPhone = await phone.changesSinceBookmark("laptop");
  await phone.merge(fromLaptop);
  await laptop.merge(fromPhone);
  await laptop.bookmark("phone");
  await phone.bookmark("laptop");
}

async function seed(laptop: Db): Promise<void> {
  const titles = ["Buy milk", "Ship the release", "Book flights"];
  const nowMs = Date.now();
  await laptop.write(
    titles.map((title, index) => ({
      op: "insert",
      collection: "todos",
      id: crypto.randomUUID(),
      values: { title, done: false, createdAtMs: nowMs + index },
    })),
  );
}

async function deviceState(db: Db): Promise<DeviceState> {
  return { todos: await db.query("todos", { orderBy: { field: "createdAtMs" } }), root: await db.root() };
}

async function handle(request: DemoRequest): Promise<DemoReply> {
  const dbs = await opened;
  switch (request.kind) {
    case "load": {
      const empty = (await dbs.laptop.root()) === undefined && (await dbs.phone.root()) === undefined;
      if (empty) await seed(dbs.laptop);
      break;
    }
    case "add":
      await dbs[request.device].insert("todos", crypto.randomUUID(), {
        title: request.title,
        done: false,
        createdAtMs: Date.now(),
      });
      break;
    case "rename":
      await dbs[request.device].update("todos", request.id, { title: request.title });
      break;
    case "setDone":
      await dbs[request.device].update("todos", request.id, { done: request.done });
      break;
    case "delete":
      await dbs[request.device].delete("todos", request.id);
      break;
    case "setOnline":
      online = request.online;
      break;
  }
  if (online) await sync(dbs.laptop, dbs.phone);
  return {
    kind: "state",
    online,
    devices: { laptop: await deviceState(dbs.laptop), phone: await deviceState(dbs.phone) },
  };
}

// One request at a time: a write that came between a sync's reading of the changes and its
// bookmark would never be sent.
let last: Promise<void> = Promise.resolve();
onmessage = (event: MessageEvent<DemoRequest>) => {
  last = last
    .then(() => handle(event.data))
    .catch((error: unknown): DemoReply => ({ kind: "failed", message: error instanceof Error ? error.message : String(error) }))
    .then((reply) => postMessage(reply));
};
