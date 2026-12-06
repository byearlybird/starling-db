// A sync leaves both copies with the same records, so merging changes the agents' copies too. The
// page can merge again in another order. To allow that, the worker keeps the bytes of all five
// databases as they were when the agents finished. Each round of merging starts from those bytes.
import { openInMemory, type SharedDb, type Stamp } from "@starlingdb/core";
import { AGENTS, SEED, type Contact, type Crm } from "./agents-demo-script";

export type DemoRequest =
  | { kind: "start" }
  | { kind: "write"; agent: number; step: number }
  /** Puts all five databases back as they were when the agents finished. */
  | { kind: "beginMerging" }
  | { kind: "merge"; agent: number }
  /** Syncs the main database with every copy once more, so that all five databases hold the same records. */
  | { kind: "settle" };

export type ContactRow = { id: string } & (
  | { kind: "live"; values: Contact; stamps: Record<string, Stamp> }
  | { kind: "deleted" }
);
export type CopyState = { records: number; root: string | undefined };
export type MainState = CopyState & { contacts: ContactRow[]; notes: number };
export type DemoState = {
  main: MainState;
  agents: CopyState[];
  merges: { agent: number; changed: number; root: string | undefined }[];
};
export type DemoReply = { id: number } & (
  | { kind: "state"; state: DemoState }
  | { kind: "failed"; message: string }
);

type Db = SharedDb<Crm>;
type Open = { main: Db; agents: Db[] };

let open: Open | undefined;
let finished: { main: Uint8Array; agents: Uint8Array[] } | undefined;
let merges: DemoState["merges"] = [];

async function close(dbs: Open | undefined): Promise<void> {
  if (dbs) await Promise.all([dbs.main, ...dbs.agents].map((db) => db.close()));
}

function copies(bytes: Uint8Array): Promise<Db[]> {
  return Promise.all(AGENTS.map((agent) => openInMemory<Crm>(agent.device, bytes)));
}

async function start(): Promise<Open> {
  await close(open);
  const main = await openInMemory<Crm>("main");
  await main.write(
    SEED.map(({ id, values }) => ({ op: "insert", collection: "contacts", id, values })),
  );
  return { main, agents: await copies(await main.toBytes()) };
}

async function restore(saved: NonNullable<typeof finished>): Promise<Open> {
  await close(open);
  return {
    main: await openInMemory<Crm>("main", saved.main),
    agents: await Promise.all(
      AGENTS.map((agent, index) => openInMemory<Crm>(agent.device, saved.agents[index])),
    ),
  };
}

async function copyState(db: Db): Promise<CopyState> {
  return {
    records: (await db.count("contacts")) + (await db.count("notes")),
    root: await db.root(),
  };
}

async function mainState(db: Db): Promise<MainState> {
  const live = await db.query("contacts");
  const contacts: ContactRow[] = [];
  for (const { id, values } of live) {
    const stamps = await db.stamps("contacts", id);
    if (!stamps) throw new Error(`contacts/${id} is live but has no stamps`);
    contacts.push({ id, kind: "live", values, stamps });
  }
  for (const id of await db.deletedIds("contacts")) contacts.push({ id, kind: "deleted" });
  return { ...(await copyState(db)), contacts, notes: await db.count("notes") };
}

async function handle(request: DemoRequest): Promise<DemoState> {
  if (request.kind === "start") {
    open = await start();
    finished = undefined;
    merges = [];
  }
  if (!open) throw new Error("the demo has not started");
  switch (request.kind) {
    case "start":
      break;
    case "write": {
      const step = AGENTS[request.agent].steps[request.step];
      const db = open.agents[request.agent];
      if (step.kind === "insert" && step.collection === "contacts")
        await db.insert("contacts", step.id, step.values);
      else if (step.kind === "insert") await db.insert("notes", step.id, step.values);
      else if (step.kind === "update") await db.update(step.collection, step.id, step.values);
      else if (step.kind === "delete") await db.delete(step.collection, step.id);
      break;
    }
    case "beginMerging":
      finished ??= {
        main: await open.main.toBytes(),
        agents: await Promise.all(open.agents.map((db) => db.toBytes())),
      };
      open = await restore(finished);
      merges = [];
      break;
    case "merge": {
      const copy = open.agents[request.agent];
      const { changed } = await open.main.sync((sent) => copy.answerSync(sent));
      merges.push({ agent: request.agent, changed: changed.length, root: await open.main.root() });
      break;
    }
    case "settle":
      for (const copy of open.agents) await open.main.sync((sent) => copy.answerSync(sent));
      break;
  }
  return {
    main: await mainState(open.main),
    agents: await Promise.all(open.agents.map(copyState)),
    merges,
  };
}

// The worker handles one request at a time, so each reply shows the five databases as that
// request left them.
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
