import { Card, CardContent, CardHeader, CardTitle } from "@byearlybird/ui";
import type { ReactNode } from "react";

export function FeatureCard({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
      </CardHeader>
      <CardContent className="[&_a]:text-accent">{children}</CardContent>
    </Card>
  );
}
