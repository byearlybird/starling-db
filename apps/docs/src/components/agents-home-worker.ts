// The databases are in memory.
import { memory, open, type SharedDb } from "@starlingdb/core";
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
export type DemoReply = { id: number } & (
  | { kind: "state"; state: DemoState }
  | { kind: "failed"; message: string }
);

type Db = SharedDb<Crm>;

let main: Db | undefined;
let copies: Db[] = [];

async function closeAll(): Promise<void> {
  for (const db of [main, ...copies]) await db?.close();
  main = undefined;
  copies = [];
}

async function state(): Promise<DemoState> {
  if (!main) throw new Error("the demo has not started");
  const contacts: ContactRow[] = [];
  for (const { id, values } of await main.query("contacts")) {
    const stamps = (await main.stamps("contacts", id)) ?? {};
    const writers = [...new Set(Object.values(stamps).map((stamp) => stamp.device))];
    contacts.push({
      id,
      kind: "live",
      values,
      writers: writers.filter((device) => device !== "main"),
    });
  }
  for (const id of await main.deletedIds("contacts")) contacts.push({ id, kind: "deleted" });
  return {
    main: { contacts, root: await main.root() },
    agents: await Promise.all(AGENTS.map((_, index) => copies[index]?.root())),
  };
}

async function handle(request: DemoRequest): Promise<DemoState> {
  switch (request.kind) {
    case "start":
      await closeAll();
      main = await open<Crm>("main", { device: "main", adapter: memory() });
      await main.transaction((tx) => {
        for (const { id, values } of SEED) tx.insert("contacts", id, values);
      });
      break;
    case "run": {
      if (!main) throw new Error("the demo has not started");
      const bytes = await main.toBytes();
      copies = await Promise.all(
        AGENTS.map(({ device }) =>
          open<Crm>(device, { device, adapter: memory({ [device]: bytes }) }),
        ),
      );
      for (const [index, agent] of AGENTS.entries()) {
        for (const write of agent.writes) {
          if (write.kind === "update")
            await copies[index].update("contacts", write.id, write.values);
          else await copies[index].delete("contacts", write.id);
        }
      }
      break;
    }
    case "merge": {
      if (!main) throw new Error("the demo has not started");
      const into = main;
      for (const copy of copies) await into.sync((sent) => copy.answerSync(sent));
      for (const copy of copies) await into.sync((sent) => copy.answerSync(sent));
      break;
    }
  }
  return state();
}

// The worker handles one request at a time, so each reply shows the databases as that request
// left them.
let last: Promise<void> = Promise.resolve();
onmessage = (event: MessageEvent<{ id: number; request: DemoRequest }>) => {
  const { id, request } = event.data;
  last = last
    .then(() => handle(request))
    .then(
      (state): DemoReply => ({ id, kind: "state", state }),
      (error: unknown): DemoReply => ({
        id,
        kind: "failed",
        message: error instanceof Error ? error.message : String(error),
      }),
    )
    .then((reply) => postMessage(reply));
};
