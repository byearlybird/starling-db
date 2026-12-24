// The databases are in memory, not in OPFS files. So if the file format changes during the alpha,
// a visitor is not left with files that no longer open.
import { type HeldDb, memory, open, type SharedDb, sync } from "@starlingdb/core";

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
type Shared = SharedDb<Schema>;

const opened: Promise<Record<DeviceName, Shared>> = Promise.all([
  open<Schema>("laptop", { device: "laptop", adapter: memory() }),
  open<Schema>("phone", { device: "phone", adapter: memory() }),
]).then(([laptop, phone]) => ({ laptop, phone }));

let online = true;

async function syncDevices(laptop: Shared, phone: Shared): Promise<void> {
  await sync(laptop, (request) => phone.use((db) => db.answerSync(request)));
}

function seed(db: HeldDb<Schema>): void {
  const titles = ["Buy milk", "Ship the release", "Book flights"];
  const nowMs = Date.now();
  db.transaction((tx) => {
    titles.forEach((title, index) => {
      tx.insert("todos", crypto.randomUUID(), { title, done: false, createdAtMs: nowMs + index });
    });
  });
}

function deviceState(db: HeldDb<Schema>): DeviceState {
  return { todos: db.query("todos", { orderBy: { createdAtMs: "asc" } }), root: db.root() };
}

async function handle(request: DemoRequest): Promise<DemoReply> {
  const dbs = await opened;
  switch (request.kind) {
    case "load": {
      const roots = await Promise.all([dbs.laptop, dbs.phone].map((d) => d.use((db) => db.root())));
      if (roots.every((root) => root === undefined)) await dbs.laptop.use(seed);
      break;
    }
    case "add":
      await dbs[request.device].use((db) =>
        db.insert("todos", crypto.randomUUID(), {
          title: request.title,
          done: false,
          createdAtMs: Date.now(),
        }),
      );
      break;
    case "rename":
      await dbs[request.device].use((db) =>
        db.update("todos", request.id, { title: request.title }),
      );
      break;
    case "setDone":
      await dbs[request.device].use((db) => db.update("todos", request.id, { done: request.done }));
      break;
    case "delete":
      await dbs[request.device].use((db) => db.delete("todos", request.id));
      break;
    case "setOnline":
      online = request.online;
      break;
  }
  if (online) await syncDevices(dbs.laptop, dbs.phone);
  return {
    kind: "state",
    online,
    devices: { laptop: await dbs.laptop.use(deviceState), phone: await dbs.phone.use(deviceState) },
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
