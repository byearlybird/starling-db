import { Card, CardHeader, CardTitle } from "@byearlybird/ui";

type PageLinkProps = { direction: "prev" | "next"; href: string; label: string };

export function PageLink({ direction, href, label }: PageLinkProps) {
  const isNext = direction === "next";
  return (
    <Card
      interaction="pressable"
      render={<a href={href} rel={direction} />}
      className={`no-underline hover:border-border-strong ${isNext ? "text-end sm:col-start-2" : ""}`}
    >
      <CardHeader className="pb-5">
        <span className="text-caption text-text-muted">{isNext ? "Next" : "Previous"}</span>
        <CardTitle>{label}</CardTitle>
      </CardHeader>
    </Card>
  );
}
