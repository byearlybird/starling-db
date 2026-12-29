// The databases are in memory, not in OPFS files. So if the file format changes during the alpha,
// a visitor is not left with files that no longer open.
import { type Db, openMemory, sync } from "@byearlybird/starling-db";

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

type Schema = { todos: Todo };

const opened: Promise<Record<DeviceName, Db<Schema>>> = Promise.all([
  openMemory<Schema>({ device: "laptop" }),
  openMemory<Schema>({ device: "phone" }),
]).then(([laptop, phone]) => ({ laptop, phone }));

let online = true;

function seed(db: Db<Schema>): void {
  const titles = ["Buy milk", "Ship the release", "Book flights"];
  const nowMs = Date.now();
  db.transaction((tx) => {
    titles.forEach((title, index) => {
      tx.insert("todos", crypto.randomUUID(), { title, done: false, createdAtMs: nowMs + index });
    });
  });
}

function deviceState(db: Db<Schema>): DeviceState {
  return { todos: db.query("todos", { orderBy: { createdAtMs: "asc" } }), root: db.root() };
}

async function handle(request: DemoRequest): Promise<DemoReply> {
  const dbs = await opened;
  switch (request.kind) {
    case "load": {
      if (!dbs.laptop.root() && !dbs.phone.root()) seed(dbs.laptop);
      break;
    }
    case "add":
      dbs[request.device].insert("todos", crypto.randomUUID(), {
        title: request.title,
        done: false,
        createdAtMs: Date.now(),
      });
      break;
    case "rename":
      dbs[request.device].update("todos", request.id, { title: request.title });
      break;
    case "setDone":
      dbs[request.device].update("todos", request.id, { done: request.done });
      break;
    case "delete":
      dbs[request.device].delete("todos", request.id);
      break;
    case "setOnline":
      online = request.online;
      break;
  }
  if (online) await sync(dbs.laptop, (request) => dbs.phone.answerSync(request));
  return {
    kind: "state",
    online,
    devices: { laptop: deviceState(dbs.laptop), phone: deviceState(dbs.phone) },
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
