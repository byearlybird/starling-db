// What the four example apps share, built from Starling Mono's components: the page around them,
// a name form, a list of tasks or of things to open, a one-field form, a panel and a link to share.
import { QRCodeSVG } from "qrcode.react";
import { useState, type FormEvent, type ReactNode } from "react";
import { Button, Checkbox, SyncStatus, TextField, type SyncState } from "./components";

/** The page: an eyebrow naming the example (or a way back), a title, the sync status, and what's under them. */
export function Page({
  eyebrow,
  title,
  status,
  back,
  children,
}: {
  eyebrow?: string;
  /** A string is set in Geist Pixel; pass an `EditableText` with the `app-title` class for one that can be edited. */
  title: ReactNode;
  status: SyncState;
  /** Shows "← Projects" in place of the eyebrow. */
  back?: () => void;
  children: ReactNode;
}) {
  return (
    <main className="app">
      <header className="app-header">
        <div className="app-heading">
          {back ? (
            <Button variant="ghost" size="sm" className="app-back" onClick={back}>
              ← Projects
            </Button>
          ) : (
            <p className="app-eyebrow">{eyebrow}</p>
          )}
          {typeof title === "string" ? <h1 className="app-title">{title}</h1> : title}
        </div>
        <SyncStatus state={status} detail={status === "offline" ? "Saved on this device" : undefined} />
      </header>
      {children}
    </main>
  );
}

/** Text to change in place: saved when it loses focus or on Enter, if it changed. */
export function EditableText({ value, label, className, onRename }: { value: string; label: string; className: string; onRename: (value: string) => void }) {
  return (
    // Keyed by the value, so a value that changes on another device replaces what is shown.
    <input
      key={value}
      className={className}
      defaultValue={value}
      aria-label={label}
      onBlur={(event) => {
        const next = event.target.value.trim();
        if (next && next !== value) onRename(next);
      }}
      onKeyDown={(event) => event.key === "Enter" && event.currentTarget.blur()}
    />
  );
}

/** The first page: asks for the name other people see. */
export function NameForm({ eyebrow, status, hint, onSave }: { eyebrow: string; status: SyncState; hint: string; onSave: (name: string) => void }) {
  const [name, setName] = useState("");
  function save(event: FormEvent) {
    event.preventDefault();
    if (name.trim()) onSave(name.trim());
  }
  return (
    <Page eyebrow={eyebrow} title="Welcome" status={status}>
      <form className="app-panel" onSubmit={save}>
        <TextField label="Your name" hint={hint} value={name} onChange={(event) => setName(event.target.value)} autoFocus />
        <div className="app-actions">
          <Button variant="primary" type="submit">
            Save name
          </Button>
        </div>
      </form>
    </Page>
  );
}

/** One text field and its button, cleared after each submit. */
export function AddForm({ placeholder, action, onAdd }: { placeholder: string; action: string; onAdd: (text: string) => void }) {
  const [text, setText] = useState("");
  function submit(event: FormEvent) {
    event.preventDefault();
    if (!text.trim()) return;
    onAdd(text.trim());
    setText("");
  }
  return (
    <form className="app-add" onSubmit={submit}>
      <input className="st-input" value={text} onChange={(event) => setText(event.target.value)} placeholder={placeholder} aria-label={placeholder} />
      <Button variant="primary" type="submit">
        {action}
      </Button>
    </form>
  );
}

/** A task as the apps' queries give it: starlingdb's `Found<Task>`. */
export type TaskItem = { id: string; values: { title: string; done: boolean } };

/** Tasks to tick, rename in place and delete. */
export function TaskList({
  tasks,
  onDone,
  onRename,
  onDelete,
}: {
  tasks: TaskItem[];
  onDone: (id: string, done: boolean) => void;
  onRename: (id: string, title: string) => void;
  onDelete: (task: TaskItem) => void;
}) {
  if (tasks.length === 0) return <p className="app-empty">Nothing to do.</p>;
  return (
    <ul className="app-list">
      {tasks.map((task) => (
        <li key={task.id} className={task.values.done ? "app-done" : undefined}>
          <Checkbox checked={task.values.done} onChange={(event) => onDone(task.id, event.target.checked)} aria-label="Done" />
          <EditableText className="app-list-title" value={task.values.title} label="Title" onRename={(title) => onRename(task.id, title)} />
          <Button variant="ghost" size="sm" onClick={() => onDelete(task)} aria-label="Delete task">
            ×
          </Button>
        </li>
      ))}
    </ul>
  );
}

/** Things to open, by name, or `empty` when there are none. */
export function OpenList({ items, empty, onOpen }: { items: { id: string; name: string }[]; empty: string; onOpen: (id: string) => void }) {
  if (items.length === 0) return <p className="app-empty">{empty}</p>;
  return (
    <ul className="app-list">
      {items.map(({ id, name }) => (
        <li key={id}>
          <Button variant="ghost" className="app-list-open" onClick={() => onOpen(id)}>
            {name}
          </Button>
        </li>
      ))}
    </ul>
  );
}

/** A bordered panel with a heading. */
export function Panel({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="app-panel">
      <h2 className="app-panel-title">{title}</h2>
      {children}
    </section>
  );
}

/** A link to open on another device: as a QR code to scan, and a button that copies it. */
export function ShareLink({ link, intro, warning }: { link: string; intro: string; warning: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="app-share">
      <p>{intro}</p>
      {/* Black on white in both themes: that's what cameras read best. */}
      <div className="app-qr">
        <QRCodeSVG value={link} size={168} marginSize={2} />
      </div>
      <Button
        onClick={() =>
          navigator.clipboard.writeText(link).then(() => {
            setCopied(true);
            setTimeout(() => setCopied(false), 2000);
          })
        }
      >
        {copied ? "Copied" : "Copy link"}
      </Button>
      <p className="app-warning">{warning}</p>
    </div>
  );
}
