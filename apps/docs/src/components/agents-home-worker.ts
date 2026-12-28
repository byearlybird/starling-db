// The databases are in memory.
import { type HeldDb, memory, open, type SharedDb, sync } from "@byearlybird/starling-db";
import { AGENTS, SEED, type Contact, type Crm } from "./agents-home-script";

export type DemoRequest =
  /** Opens the main database alone, with the contacts as they start. */
  | { kind: "start" }
  /** Gives each agent a copy of the main database, and makes each agent's writes in its copy. */
  | { kind: "run" }
  /** Syncs the main database with each copy, then once more, so that all four hold the same records. */
  | { kind: "merge" };

export type ContactRow = { id: string } & (
  | {
      kind: "live";
      values: Contact;
      /** The device names of the copies that wrote a field. */ writers: string[];
    }
  | { kind: "deleted" }
);
export type DemoState = {
  main: { contacts: ContactRow[]; root: string | undefined };
  /** `undefined` until the agent has a copy. */
  agents: (string | undefined)[];
};
export type DemoReply =
  /** `after` is the request that this answers. */
  | { kind: "state"; after: DemoRequest["kind"]; state: DemoState }
  | { kind: "failed"; message: string };

let main: SharedDb<Crm> | undefined;
let copies: SharedDb<Crm>[] = [];

async function closeAll(): Promise<void> {
  for (const shared of [main, ...copies]) await shared?.close();
  main = undefined;
  copies = [];
}

function mainState(db: HeldDb<Crm>): DemoState["main"] {
  const contacts: ContactRow[] = [];
  for (const { id, values } of db.query("contacts")) {
    const stamps = db.stamps("contacts", id) ?? {};
    const writers = [...new Set(Object.values(stamps).map((stamp) => stamp.device))];
    contacts.push({
      id,
      kind: "live",
      values,
      writers: writers.filter((device) => device !== "main"),
    });
  }
  for (const id of db.deletedIds("contacts")) contacts.push({ id, kind: "deleted" });
  return { contacts, root: db.root() };
}

async function state(): Promise<DemoState> {
  if (!main) throw new Error("the demo has not started");
  return {
    main: await main.use(mainState),
    agents: await Promise.all(AGENTS.map((_, index) => copies[index]?.use((db) => db.root()))),
  };
}

async function handle(request: DemoRequest): Promise<DemoState> {
  switch (request.kind) {
    case "start":
      await closeAll();
      main = await open<Crm>("main", { device: "main", adapter: memory() });
      await main.use((db) =>
        db.transaction((tx) => {
          for (const { id, values } of SEED) tx.insert("contacts", id, values);
        }),
      );
      break;
    case "run": {
      if (!main) throw new Error("the demo has not started");
      const bytes = await main.use((db) => db.toBytes());
      copies = await Promise.all(
        AGENTS.map(({ device }) =>
          open<Crm>(device, { device, adapter: memory({ [device]: bytes }) }),
        ),
      );
      for (const [index, agent] of AGENTS.entries()) {
        await copies[index].use((db) => {
          for (const write of agent.writes) {
            if (write.kind === "update") db.update("contacts", write.id, write.values);
            else db.delete("contacts", write.id);
          }
        });
      }
      break;
    }
    case "merge": {
      if (!main) throw new Error("the demo has not started");
      for (const copy of [...copies, ...copies])
        await sync(main, (sent) => copy.use((db) => db.answerSync(sent)));
      break;
    }
  }
  return state();
}

// The worker handles one request at a time, so each reply shows the databases as that request
// left them.
let last: Promise<void> = Promise.resolve();
onmessage = ({ data: request }: MessageEvent<DemoRequest>) => {
  last = last
    .then(() => handle(request))
    .then(
      (state): DemoReply => ({ kind: "state", after: request.kind, state }),
      (error: unknown): DemoReply => ({
        kind: "failed",
        message: error instanceof Error ? error.message : String(error),
      }),
    )
    .then((reply) => postMessage(reply));
};
