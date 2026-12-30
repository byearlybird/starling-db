import { Card, Chip } from "@byearlybird/ui";
import { useEffect, useRef, useState } from "react";
import { AGENTS, SEED } from "./agents-home-script";
import type { ContactRow, DemoReply, DemoRequest, DemoState } from "./agents-home-worker";
import { CopyTitle, Wire } from "./demo-parts";

/** The URL of agents-home-worker.ts, once it is built. build.tsx fills it in. */
declare const AGENTS_HOME_WORKER: string;

type View =
  | { kind: "opening" }
  | { kind: "shown"; after: DemoRequest["kind"]; state: DemoState; busy: boolean }
  | { kind: "failed"; message: string };

type Step = {
  status: string;
  tone: "neutral" | "success";
  action: string;
  request: DemoRequest["kind"];
};

/** What the page shows after each request, and the request that its button sends next. */
const STEPS: Record<DemoRequest["kind"], Step> = {
  start: { status: "Not started", tone: "neutral", action: "Run 3 agents", request: "run" },
  run: { status: "3 copies", tone: "neutral", action: "Merge copies", request: "merge" },
  merge: { status: "Merged", tone: "success", action: "Start over", request: "start" },
};
const NOT_STARTED: { after: DemoRequest["kind"]; state: DemoState } = {
  after: "start",
  state: { main: { contacts: [], root: undefined }, agents: [] },
};

const seedOrder = new Map(SEED.map((contact, index) => [contact.id, index]));
const seedNames = new Map(SEED.map((contact) => [contact.id, contact.values.name]));

export function AgentsDemo() {
  const [view, setView] = useState<View>({ kind: "opening" });
  const workerRef = useRef<Worker>(null);

  function send(kind: DemoRequest["kind"]) {
    setView((shown) => (shown.kind === "shown" ? { ...shown, busy: true } : shown));
    workerRef.current?.postMessage({ kind } satisfies DemoRequest);
  }

  useEffect(() => {
    const worker = new Worker(AGENTS_HOME_WORKER, {
      type: "module",
    });
    workerRef.current = worker;
    worker.onmessage = ({ data }: MessageEvent<DemoReply>) => {
      if (data.kind === "failed") return setView({ kind: "failed", message: data.message });
      setView({ kind: "shown", after: data.after, state: data.state, busy: false });
    };
    worker.onerror = () => setView({ kind: "failed", message: "Could not start" });
    send("start");
    return () => worker.terminate();
  }, []);

  const { after, state } = view.kind === "shown" ? view : NOT_STARTED;
  const { main } = state;
  const step = STEPS[after];
  const merged = after === "merge";
  const contacts = [...main.contacts].sort(
    (a, b) => (seedOrder.get(a.id) ?? 0) - (seedOrder.get(b.id) ?? 0),
  );

  return (
    <section
      aria-label="Three agents cleaning up copies of one contacts list"
      className="grid items-center md:grid-cols-[1fr_9.5rem_1fr]"
    >
      <Card>
        <div className="px-5 pt-4 pb-2">
          <CopyTitle
            title="Main"
            root={main.root}
            matches={after !== "run" && main.root !== undefined}
          />
        </div>
        <ul className="min-h-46 px-5 pb-4">
          {contacts.map((contact) => (
            <Contact key={contact.id} contact={contact} />
          ))}
        </ul>
      </Card>
      <Wire
        tone={view.kind === "failed" ? "danger" : step.tone}
        status={view.kind === "failed" ? view.message : step.status}
        action={step.action}
        disabled={view.kind !== "shown" || view.busy}
        onAction={() => send(step.request)}
      />
      <div className="flex flex-col gap-3">
        {AGENTS.map((agent, index) => (
          <Card key={agent.device} className="gap-1 px-5 py-3">
            <CopyTitle title={agent.label} root={state.agents[index]} matches={merged} />
            <p className="text-label text-text-muted">
              {after === "start" ? "Waiting for a copy." : agent.summary}
              {merged && " Merged."}
            </p>
          </Card>
        ))}
      </div>
      <p className="mx-auto mt-6 max-w-2xl text-center text-label text-text-muted md:col-span-3">
        Three agents clean up one contacts list. Each gets its own copy, so none of them waits. Then
        the copies merge back. Two agents change Ada, and both changes are kept. When the root
        hashes match, all four hold the same records.
      </p>
    </section>
  );
}

function changedBy(contact: ContactRow): string[] {
  const agents =
    contact.kind === "live"
      ? AGENTS.filter((agent) => contact.writers.includes(agent.device))
      : AGENTS.filter((agent) =>
          agent.writes.some((write) => write.kind === "delete" && write.id === contact.id),
        );
  return agents.map((agent) => agent.label);
}

function Contact({ contact }: { contact: ContactRow }) {
  const deleted = contact.kind === "deleted";
  return (
    <li className="flex h-10 items-center gap-2">
      <span
        className={`whitespace-nowrap ${deleted ? "text-text-muted line-through" : "text-text"}`}
      >
        {deleted ? seedNames.get(contact.id) : contact.values.name}
      </span>
      <span className="truncate text-label text-text-muted">
        {deleted ? "deleted" : contact.values.title}
      </span>
      <span className="ms-auto flex shrink-0 gap-1">
        {changedBy(contact).map((label) => (
          <Chip key={label}>{label}</Chip>
        ))}
      </span>
    </li>
  );
}
