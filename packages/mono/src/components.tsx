// Starling Mono's components, as the system's components/bundle.js draws them, in typed React.
// Only the ones the example apps use; the system also has Select, Tabs, LabelChip, the status and
// priority glyphs, IssueCard and BoardColumn.
import { useId, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode } from "react";

const cx = (...names: (string | false | undefined)[]) => names.filter(Boolean).join(" ");

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  /** primary: the one main action in a view. secondary (default): everything else. ghost: toolbar actions. danger: deletes. */
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "sm" | "md";
}

/** A square, bordered button. Label it with a verb and an object: "Add task", not "Add". */
export function Button({ variant = "secondary", size = "md", className, ...rest }: ButtonProps) {
  return <button type="button" {...rest} className={cx("st-btn", `st-btn-${variant}`, size === "sm" && "st-btn-sm", className)} />;
}

export interface TextFieldProps extends InputHTMLAttributes<HTMLInputElement> {
  label?: string;
  hint?: string;
}

/** A labelled single-line input, with an optional hint under it. */
export function TextField({ label, hint, id, className, ...rest }: TextFieldProps) {
  const autoId = useId();
  const inputId = id ?? autoId;
  return (
    <div className={cx("st-field", className)}>
      {label && (
        <label className="st-field-label" htmlFor={inputId}>
          {label}
        </label>
      )}
      <input className="st-input" type="text" {...rest} id={inputId} aria-describedby={hint ? `${inputId}-hint` : undefined} />
      {hint && (
        <p id={`${inputId}-hint`} className="st-field-hint" style={{ margin: 0 }}>
          {hint}
        </p>
      )}
    </div>
  );
}

export interface CheckboxProps extends InputHTMLAttributes<HTMLInputElement> {
  label?: ReactNode;
}

/** A 16px square checkbox; checked fills with ink. */
export function Checkbox({ label, className, ...rest }: CheckboxProps) {
  return (
    <label className={cx("st-check", className)}>
      <input {...rest} type="checkbox" />
      {label && <span>{label}</span>}
    </label>
  );
}

export type SyncState = "synced" | "syncing" | "offline";
const syncNames: Record<SyncState, string> = { synced: "Synced", syncing: "Syncing", offline: "Offline" };

/** The local-first sync state, as a small pill. Offline is a normal state: say so in `detail`. */
export function SyncStatus({ state, detail }: { state: SyncState; detail?: string }) {
  return (
    <span className={cx("st-sync", `st-sync-${state}`)} role="status">
      <span className="st-sync-dot" aria-hidden="true" />
      {syncNames[state]}
      {detail && <span className="st-sync-detail">{detail}</span>}
    </span>
  );
}
