import { useId, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode } from "react";

const cx = (...names: (string | false | undefined)[]) => names.filter(Boolean).join(" ");

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  /**
   * primary: the one main action in a view.
   * secondary (default): everything else.
   * ghost: toolbar actions.
   * danger: deletes.
   */
  variant?: "primary" | "secondary" | "ghost" | "danger";
  size?: "sm" | "md";
}

/** Label it with a verb and an object: "Add task", not "Add". */
export function Button({ variant = "secondary", size = "md", className, ...rest }: ButtonProps) {
  return (
    <button
      type="button"
      {...rest}
      className={cx("st-btn", `st-btn-${variant}`, size === "sm" && "st-btn-sm", className)}
    />
  );
}

export interface TextFieldProps extends InputHTMLAttributes<HTMLInputElement> {
  label?: string;
  hint?: string;
}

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
      <input
        className="st-input"
        type="text"
        {...rest}
        id={inputId}
        aria-describedby={hint ? `${inputId}-hint` : undefined}
      />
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

export function Checkbox({ label, className, ...rest }: CheckboxProps) {
  return (
    <label className={cx("st-check", className)}>
      <input {...rest} type="checkbox" />
      {label && <span>{label}</span>}
    </label>
  );
}

export type SyncState = "synced" | "syncing" | "offline";
const syncNames: Record<SyncState, string> = {
  synced: "Synced",
  syncing: "Syncing",
  offline: "Offline",
};

/** Offline is a normal state, so use `detail` to tell the user that. */
export function SyncStatus({ state, detail }: { state: SyncState; detail?: string }) {
  return (
    <span className={cx("st-sync", `st-sync-${state}`)} role="status">
      <span className="st-sync-dot" aria-hidden="true" />
      {syncNames[state]}
      {detail && <span className="st-sync-detail">{detail}</span>}
    </span>
  );
}
