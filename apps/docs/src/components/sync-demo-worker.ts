// The databases are in memory, not in OPFS files. So if the file format changes during the alpha,
// a visitor is not left with files that no longer open.
import { memory, open, type SharedDb } from "@starlingdb/core";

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
  open<{ todos: Todo }>("laptop", { device: "laptop", adapter: memory() }),
  open<{ todos: Todo }>("phone", { device: "phone", adapter: memory() }),
]).then(([laptop, phone]) => ({ laptop, phone }));

let online = true;

async function sync(laptop: Db, phone: Db): Promise<void> {
  await laptop.sync((request) => phone.answerSync(request));
}

async function seed(laptop: Db): Promise<void> {
  const titles = ["Buy milk", "Ship the release", "Book flights"];
  const nowMs = Date.now();
  await laptop.transaction((tx) => {
    titles.forEach((title, index) => {
      tx.insert("todos", crypto.randomUUID(), { title, done: false, createdAtMs: nowMs + index });
    });
  });
}

async function deviceState(db: Db): Promise<DeviceState> {
  return {
    todos: await db.query("todos", { orderBy: { createdAtMs: "asc" } }),
    root: await db.root(),
  };
}

async function handle(request: DemoRequest): Promise<DemoReply> {
  const dbs = await opened;
  switch (request.kind) {
    case "load": {
      const empty =
        (await dbs.laptop.root()) === undefined && (await dbs.phone.root()) === undefined;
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

// The worker handles one request at a time, so each reply shows the two devices as that request
// left them.
let last: Promise<void> = Promise.resolve();
onmessage = (event: MessageEvent<DemoRequest>) => {
  last = last
    .then(() => handle(event.data))
    .catch((error: unknown): DemoReply => ({
      kind: "failed",
      message: error instanceof Error ? error.message : String(error),
    }))
    .then((reply) => postMessage(reply));
};
