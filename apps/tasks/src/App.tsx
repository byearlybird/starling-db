import { useState } from "react";
import { AddForm, Button, Page, Panel, ShareLink, TaskList } from "@starlingdb/mono";
import { accountLink } from "./account";
import { account, useDatabase, useQuery, useSyncStatus } from "./client";

export function App() {
  const db = useDatabase("tasks");
  const { data: tasks } = useQuery("tasks", "tasks");
  const status = useSyncStatus();
  const [sharing, setSharing] = useState(false);
  if (!tasks) return null;

  return (
    <Page>
      <Page.Header status={status}>
        <Page.Eyebrow>Starling example · Tasks</Page.Eyebrow>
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
        <Button onClick={() => setSharing(!sharing)}>
          {sharing ? "Hide the link" : "Add a device"}
        </Button>
      </div>
      {sharing && (
        <Panel title="Add a device">
          <ShareLink
            link={accountLink(account)}
            intro="Scan this with your phone, or open the link on another computer. Both then show the same tasks."
            warning="Anyone with this link can read and change your tasks. Keep it to your own devices."
          />
        </Panel>
      )}
    </Page>
  );
}
