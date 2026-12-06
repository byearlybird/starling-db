import { useEffect, useState } from "react";
import { AddForm, Button, Page, Panel, ShareLink, TaskList } from "@starlingdb/mono";
import { secretLink } from "./secret";
import { secret, serverRecords, useDatabase, useQuery, useSyncStatus } from "./client";

export function App() {
  const db = useDatabase("tasks");
  const { data: tasks } = useQuery("tasks", "tasks");
  const status = useSyncStatus();
  const [open, setOpen] = useState<"device" | "server">();
  if (!tasks) return null;

  const toggle = (panel: "device" | "server") => setOpen(open === panel ? undefined : panel);

  return (
    <Page>
      <Page.Header status={status}>
        <Page.Eyebrow>Starling example · Tasks encrypted</Page.Eyebrow>
        <Page.Title>Tasks</Page.Title>
      </Page.Header>
      <AddForm
        placeholder="What needs doing?"
        action="Add task"
        onAdd={(title) => db.mutate.add(title)}
      />
      <TaskList
        tasks={tasks}
        onDone={(id, done) => db.mutate.setDone(id, done)}
        onRename={(id, title) => db.mutate.rename(id, title)}
        onDelete={(task) => db.mutate.remove(task.id)}
      />
      <div className="app-actions">
        <Button onClick={() => toggle("device")}>Add a device</Button>
        <Button onClick={() => toggle("server")}>Show what the server sees</Button>
      </div>
      {open === "device" && (
        <Panel title="Add a device">
          <ShareLink
            link={secretLink(secret)}
            intro="Scan this with your phone, or open the link on another computer. Both then show the same tasks."
            warning="The link holds your secret: anyone with it can read and change your tasks. The server never gets it. If every device loses it, the tasks can't be opened again."
          />
        </Panel>
      )}
      {open === "server" && <ServerView status={status} />}
    </Page>
  );
}

function ServerView({ status }: { status: string }) {
  const [records, setRecords] = useState<{ collection: string; id: string; record: string }[]>();
  // Load again after each sync, because only then does the server hold what changed here.
  useEffect(() => {
    if (status === "synced") void serverRecords().then(setRecords);
  }, [status]);
  if (!records) return null;
  return (
    <Panel title="What the server sees">
      <p className="app-note">
        {records.length} records. Each field keeps its stamp, which syncing needs; its name is
        hashed and its value is sealed with AES-GCM.
      </p>
      {records.map(({ collection, id, record }) => (
        <pre key={id} className="app-code">
          {collection}/{id}
          {"\n"}
          {record.length > 120 ? `${record.slice(0, 120)}…` : record}
        </pre>
      ))}
    </Panel>
  );
}
