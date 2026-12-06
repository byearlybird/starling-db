import { QRCodeSVG } from "qrcode.react";
import { useState, type FormEvent, type ReactNode } from "react";
import { Button, Checkbox, SyncStatus, TextField, type SyncState } from "./components";

/**
 * The frame of every screen. Compose it from its parts:
 *
 *     <Page>
 *       <Page.Header status={status}>
 *         <Page.Eyebrow>Starling example</Page.Eyebrow>
 *         <Page.Title>Tasks</Page.Title>
 *       </Page.Header>
 *       …
 *     </Page>
 */
export function Page({ children }: { children: ReactNode }) {
  return <main className="app">{children}</main>;
}

/** Holds a `Page.Eyebrow` or a `Page.Back`, then a `Page.Title`. For a title that can be edited, use an `EditableText` with the `app-title` class instead. */
function PageHeader({ status, children }: { status: SyncState; children: ReactNode }) {
  return (
    <header className="app-header">
      <div className="app-heading">{children}</div>
      <SyncStatus
        state={status}
        detail={status === "offline" ? "Saved on this device" : undefined}
      />
    </header>
  );
}

function PageEyebrow({ children }: { children: ReactNode }) {
  return <p className="app-eyebrow">{children}</p>;
}

/** Goes where the eyebrow would, on a screen that was opened from another. */
function PageBack({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <Button variant="ghost" size="sm" className="app-back" onClick={onClick}>
      {children}
    </Button>
  );
}

/** Set in Geist Pixel. */
function PageTitle({ children }: { children: ReactNode }) {
  return <h1 className="app-title">{children}</h1>;
}

Page.Header = PageHeader;
Page.Eyebrow = PageEyebrow;
Page.Back = PageBack;
Page.Title = PageTitle;

/** Text to change in place. If it changed, it is saved when it loses focus or on Enter. */
export function EditableText({
  value,
  label,
  className,
  onRename,
}: {
  value: string;
  label: string;
  className: string;
  onRename: (value: string) => void;
}) {
  return (
    // Keyed by the value, so that a change made on another device replaces what is shown.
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

/** Asks for the person's name. Put it in a `Page`. */
export function NameForm({ hint, onSave }: { hint: string; onSave: (name: string) => void }) {
  const [name, setName] = useState("");
  function save(event: FormEvent) {
    event.preventDefault();
    if (name.trim()) onSave(name.trim());
  }
  return (
    <form className="app-panel" onSubmit={save}>
      <TextField
        label="Your name"
        hint={hint}
        value={name}
        onChange={(event) => setName(event.target.value)}
        autoFocus
      />
      <div className="app-actions">
        <Button variant="primary" type="submit">
          Save name
        </Button>
      </div>
    </form>
  );
}

/** One text field and its button, cleared after each submit. */
export function AddForm({
  placeholder,
  action,
  onAdd,
}: {
  placeholder: string;
  action: string;
  onAdd: (text: string) => void;
}) {
  const [text, setText] = useState("");
  function submit(event: FormEvent) {
    event.preventDefault();
    if (!text.trim()) return;
    onAdd(text.trim());
    setText("");
  }
  return (
    <form className="app-add" onSubmit={submit}>
      <input
        className="st-input"
        value={text}
        onChange={(event) => setText(event.target.value)}
        placeholder={placeholder}
        aria-label={placeholder}
      />
      <Button variant="primary" type="submit">
        {action}
      </Button>
    </form>
  );
}

/** A task as the apps' queries return it: starlingdb's `Found<Task>`. */
export type TaskItem = { id: string; values: { title: string; done: boolean } };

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
          <Checkbox
            checked={task.values.done}
            onChange={(event) => onDone(task.id, event.target.checked)}
            aria-label="Done"
          />
          <EditableText
            className="app-list-title"
            value={task.values.title}
            label="Title"
            onRename={(title) => onRename(task.id, title)}
          />
          <Button variant="ghost" size="sm" onClick={() => onDelete(task)} aria-label="Delete task">
            ×
          </Button>
        </li>
      ))}
    </ul>
  );
}

/** A list of things to open, by name. Shows `empty` when there are none. */
export function OpenList({
  items,
  empty,
  onOpen,
}: {
  items: { id: string; name: string }[];
  empty: string;
  onOpen: (id: string) => void;
}) {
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

export function Panel({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="app-panel">
      <h2 className="app-panel-title">{title}</h2>
      {children}
    </section>
  );
}

export function ShareLink({
  link,
  intro,
  warning,
}: {
  link: string;
  intro: string;
  warning: string;
}) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="app-share">
      <p>{intro}</p>
      {/* Black on white in both themes, because cameras read that best. */}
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
