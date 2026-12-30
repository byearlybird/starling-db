import type { ReactNode } from "react";
import { snippet } from "../snippet";
import { CodeBlock } from "./code-block";

type HeroProps = { title: ReactNode; tagline: string; children: ReactNode };

/** A headline with code beside it. */
export function Hero({ title, tagline, children }: HeroProps) {
  return (
    <div className="grid grid-cols-[minmax(0,1fr)] items-center gap-x-12 gap-y-8 pt-12 pb-8 md:pt-20 lg:grid-cols-[auto_minmax(0,1fr)]">
      <div className="flex flex-col items-start gap-5">
        <h1 className="font-title text-[clamp(2rem,8vw,3.25rem)] leading-[1.05] font-medium tracking-[-0.025em] min-[22rem]:whitespace-nowrap">
          {title}
        </h1>
        <p className="text-heading font-normal text-text-muted">{tagline}</p>
        <div className="mt-2 flex gap-3">{children}</div>
      </div>
      <div className="flex min-w-0 flex-col gap-3">
        <CodeBlock code="npm install @byearlybird/starling-db" lang="bash" bare />
        <CodeBlock code={snippet("hero#hero")} lang="ts" />
      </div>
    </div>
  );
}
