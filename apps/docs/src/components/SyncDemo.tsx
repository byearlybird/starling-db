import { Button, Card, Checkbox, Input } from "@byearlybird/ui";
import { XIcon } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import { CopyTitle, Wire } from "./demo-parts";
import type { DemoReply, DemoRequest, DeviceName, DeviceState } from "./sync-demo-worker";

/** The URL of sync-demo-worker.ts, once it is built. build.tsx fills it in. */
declare const SYNC_DEMO_WORKER: string;

type DemoStatus = { kind: "opening" } | DemoReply;

const NO_TODOS: DeviceState = { todos: [], root: undefined };

export function SyncDemo() {
  const [status, setStatus] = useState<DemoStatus>({ kind: "opening" });
  const workerRef = useRef<Worker>(null);
  const send = (request: DemoRequest) => workerRef.current?.postMessage(request);

  useEffect(() => {
    const worker = new Worker(SYNC_DEMO_WORKER, {
      type: "module",
    });
    workerRef.current = worker;
    worker.onmessage = ({ data }: MessageEvent<DemoReply>) => setStatus(data);
    worker.onerror = () => setStatus({ kind: "failed", message: "Could not start" });
    worker.postMessage({ kind: "load" } satisfies DemoRequest);
    return () => worker.terminate();
  }, []);

  const devices = status.kind === "state" ? status.devices : { laptop: NO_TODOS, phone: NO_TODOS };
  const matches = status.kind === "state" && devices.laptop.root === devices.phone.root;

  return (
    <section
      aria-label="Two devices sharing a todo list"
      className="grid items-center md:grid-cols-[1fr_9.5rem_1fr]"
    >
      <Device name="laptop" label="Laptop" state={devices.laptop} matches={matches} send={send} />
      <SyncWire status={status} matches={matches} send={send} />
      <Device name="phone" label="Phone" state={devices.phone} matches={matches} send={send} />
      <p className="mx-auto mt-6 max-w-2xl text-center text-label text-text-muted md:col-span-3">
        Two real databases run in this page. Go offline, rename a todo on the laptop, and tick it on
        the phone. Then reconnect. Both changes are kept. When the root hashes match, the two hold
        the same records.
      </p>
    </section>
  );
}

type Send = (request: DemoRequest) => void;

function SyncWire({ status, matches, send }: { status: DemoStatus; matches: boolean; send: Send }) {
  if (status.kind !== "state") {
    const failed = status.kind === "failed";
    return (
      <Wire
        tone={failed ? "danger" : "neutral"}
        status={failed ? status.message : "Opening"}
        action="Go offline"
        disabled
        onAction={() => {}}
      />
    );
  }
  const { online } = status;
  const offlineText = matches ? "Offline" : "Offline, differs";
  return (
    <Wire
      tone={online ? "success" : "neutral"}
      status={online ? "Synced" : offlineText}
      action={online ? "Go offline" : "Reconnect"}
      disabled={false}
      onAction={() => send({ kind: "setOnline", online: !online })}
    />
  );
}

type DeviceProps = {
  name: DeviceName;
  label: string;
  state: DeviceState;
  matches: boolean;
  send: Send;
};

function Device({ name, label, state, matches, send }: DeviceProps) {
  const [draft, setDraft] = useState("");

  return (
    <Card>
      <div className="px-5 pt-4 pb-2">
        <CopyTitle title={label} root={state.root} matches={matches} />
      </div>
      <ul className="min-h-30 px-5">
        {state.todos.map(({ id, values }) => (
          <li key={id} className="flex h-10 items-center gap-3">
            <Checkbox
              aria-label={`${values.title}: done`}
              checked={values.done}
              onCheckedChange={(done) => send({ kind: "setDone", device: name, id, done })}
            />
            <input
              // A new title from the other device replaces the field, which holds its own text.
              key={values.title}
              aria-label="Title"
              autoComplete="off"
              defaultValue={values.title}
              className={`min-w-0 flex-1 border-b border-transparent bg-transparent text-body outline-none hover:border-border-strong focus:border-accent ${values.done ? "text-text-muted line-through" : "text-text"}`}
              onBlur={(event) => {
                const title = event.target.value;
                if (title !== values.title) send({ kind: "rename", device: name, id, title });
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") event.currentTarget.blur();
              }}
            />
            <Button
              intent="ghost"
              size="icon-sm"
              aria-label={`Delete ${values.title}`}
              onClick={() => send({ kind: "delete", device: name, id })}
            >
              <XIcon />
            </Button>
          </li>
        ))}
      </ul>
      <form
        className="mt-2 flex gap-2 border-t border-border p-3"
        onSubmit={(event) => {
          event.preventDefault();
          const title = draft.trim();
          if (title === "") return;
          send({ kind: "add", device: name, title });
          setDraft("");
        }}
      >
        <Input
          aria-label={`Add a todo on the ${name}`}
          autoComplete="off"
          placeholder="Add a todo"
          value={draft}
          onValueChange={setDraft}
          className="min-w-0 flex-1"
        />
        <Button type="submit" intent="secondary" size="sm">
          Add
        </Button>
      </form>
    </Card>
  );
}
