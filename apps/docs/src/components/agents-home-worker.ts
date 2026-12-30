import { type Db, openMemory, sync } from "@byearlybird/starling-db";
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
      /** The names given to the copies that wrote a field. */ writers: string[];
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

let main: Db<Crm> | undefined;
let copies: Db<Crm>[] = [];

function closeAll(): void {
  for (const db of [main, ...copies]) db?.close();
  main = undefined;
  copies = [];
}

/** The name that a copy was opened with. Opening it added `-` and 12 random characters. */
function nameOf(device: string): string {
  return device.slice(0, -13);
}

function mainState(db: Db<Crm>): DemoState["main"] {
  const contacts: ContactRow[] = [];
  for (const { id, values } of db.query("contacts")) {
    const stamps = db.stamps("contacts", id) ?? {};
    const writers = [...new Set(Object.values(stamps).map((stamp) => nameOf(stamp.device)))];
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

function state(): DemoState {
  if (!main) throw new Error("the demo has not started");
  return {
    main: mainState(main),
    agents: AGENTS.map((_, index) => copies[index]?.root()),
  };
}

async function handle(request: DemoRequest): Promise<DemoState> {
  switch (request.kind) {
    case "start":
      closeAll();
      main = await openMemory<Crm>({ device: "main" });
      main.transaction((tx) => {
        for (const { id, values } of SEED) tx.insert("contacts", id, values);
      });
      break;
    case "run": {
      if (!main) throw new Error("the demo has not started");
      const bytes = main.toBytes();
      copies = await Promise.all(AGENTS.map(({ device }) => openMemory<Crm>({ device, bytes })));
      for (const [index, agent] of AGENTS.entries()) {
        const copy = copies[index];
        for (const write of agent.writes) {
          if (write.kind === "update") copy.update("contacts", write.id, write.values);
          else copy.delete("contacts", write.id);
        }
      }
      break;
    }
    case "merge": {
      if (!main) throw new Error("the demo has not started");
      for (const copy of [...copies, ...copies]) await sync(main, (sent) => copy.answerSync(sent));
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
