import { Button, CardTitle, Chip, type ChipProps } from "@byearlybird/ui";

type CopyTitleProps = { title: string; root: string | undefined; matches: boolean };

/** The name of one copy of the database, beside its root hash. */
export function CopyTitle({ title, root, matches }: CopyTitleProps) {
  return (
    <div className="flex items-baseline justify-between gap-2">
      <CardTitle>{title}</CardTitle>
      <code className={`font-mono text-caption ${matches ? "text-accent" : "text-text-muted"}`}>
        {root?.slice(0, 12) ?? "none"}
      </code>
    </div>
  );
}

type WireProps = {
  tone: ChipProps["tone"];
  status: string;
  action: string;
  disabled: boolean;
  onAction: () => void;
};

/** The line between two sides of a demo, solid once they are in sync, with the button that changes it. */
export function Wire({ tone, status, action, disabled, onAction }: WireProps) {
  return (
    <div className="flex items-center justify-center gap-3 max-md:py-4 md:flex-col">
      <div className="relative flex w-full items-center justify-center">
        <span
          aria-hidden="true"
          className={`absolute inset-x-0 border-t max-md:hidden ${tone === "success" ? "border-accent" : "border-dashed border-border-strong"}`}
        />
        <span role="status" className="relative rounded-control bg-bg">
          <Chip tone={tone}>{status}</Chip>
        </span>
      </div>
      <Button intent="secondary" size="sm" disabled={disabled} onClick={onAction}>
        {action}
      </Button>
    </div>
  );
}
