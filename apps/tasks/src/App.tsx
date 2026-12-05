import { useState } from "react";
import { AddForm, Button, Page, Panel, ShareLink, TaskList } from "@starlingdb/mono";
import { accountLink } from "./account";
import { account, useDatabase, useQuery, useSyncStatus } from "./client";

export function App() {
  const db = useDatabase("tasks");
  const tasks = useQuery(db, (db) => db.tasks()); // again after each change, here or on another device
  const status = useSyncStatus();
  const [sharing, setSharing] = useState(false);
  if (!db || !tasks) return null;

  return (
    <Page eyebrow="Starling example · Tasks" title="Tasks" status={status}>
      <AddForm placeholder="What needs doing?" action="Add task" onAdd={(title) => db.add(title)} />
      <TaskList
        tasks={tasks}
        onDone={(id, done) => db.setDone(id, done)}
        onRename={(id, title) => db.rename(id, title)}
        onDelete={(task) => db.remove(task.id)}
      />
      <div className="app-actions">
        <Button onClick={() => setSharing(!sharing)}>{sharing ? "Hide the link" : "Add a device"}</Button>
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
