import { ButtonLink, Stat } from "@byearlybird/ui";
import { CaretRightIcon } from "@phosphor-icons/react/dist/ssr";
import type { ReactNode } from "react";
import { renderToString } from "react-dom/server";
import { GITHUB_URL } from "../site";
import { FeatureCard } from "./feature-card";
import { Hero } from "./hero";
import { HomeDemo } from "./home-demo";

export function Home() {
  return (
    <>
      <Hero
        title={
          <>
            Sync everywhere.
            <br />
            Surrender nothing.
          </>
        }
        tagline="The embedded database for apps and agents."
      >
        <ButtonLink href="/typescript/quickstart/">Start in TypeScript</ButtonLink>
      </Hero>

      {/* A React root of its own, which src/client/mount-demo.tsx hydrates. */}
      <div id="home-demo" dangerouslySetInnerHTML={{ __html: renderToString(<HomeDemo />) }} />

      <div className="prose">
        <h2>Works offline on every device. Stays in sync on all of them.</h2>
        <div className="my-6 grid gap-4 md:grid-cols-2">
          <FeatureCard title="No custom merge logic needed">
            When two copies change the same record, it merges field by field, and a deletion wins.
            You can merge in any order, as often as you like. The result is the same.{" "}
            <a href="/merging/">How merging works</a>
          </FeatureCard>
          <FeatureCard title="Agents work in parallel">
            Give each agent its own copy. Check its work, then merge it back or drop it. No agent
            waits, and you never need to undo anything. <a href="/agents/">Parallel agents</a>
          </FeatureCard>
        </div>

        <h2>Small to sync, small to ship</h2>
        <div className="my-6 grid gap-4 md:grid-cols-2">
          <Stat
            label="JSON to sync one change each way"
            value="10–20 KB"
            detail="From 10,000 records to a million"
          />
          <Stat label="WebAssembly module" value="206 KB" detail="Gzipped. 571 KB before." />
        </div>
        <p>
          See <a href="/merging/#what-a-sync-sends">what a sync sends</a>.
        </p>

        <h2>Questions</h2>
        <div>
          <Question title="Is it ready for production?">
            StarlingDB is in alpha, and the file format and the API can still change. We want it to
            be robust and stable, so it is tested with{" "}
            <a href={`${GITHUB_URL}/blob/main/packages/core/tests/simulation.rs`}>
              deterministic simulation
            </a>
            : seeded runs of crashes, disk failures and damaged files, after which every copy must
            hold the same records. <a href={GITHUB_URL}>Contributions</a> that fix bugs and fill
            gaps are welcome.
          </Question>
          <Question title="Where does it run?">
            Today, in <a href="/typescript/quickstart/">browsers</a>, Node and Bun, as WebAssembly.
            See <a href="/guides/server/">Sync through a server</a> for the server side.
          </Question>
          <Question title="How big is it?">
            The WebAssembly module is 571 KB, or 206 KB gzipped.
          </Question>
          <Question title="Do I need a server?">
            No. Any two copies can sync. Each request and answer is plain JSON, and you can send it
            any way you like. To sync a user’s devices, most apps run a server that holds one more
            copy. You can run that server <a href="/guides/server/">under Node or Bun</a>. It has no
            merge logic of its own.
          </Question>
        </div>

        <h2>Start building</h2>
        <div className="mt-6 mb-12">
          <ButtonLink href="/typescript/quickstart/">Start in TypeScript</ButtonLink>
        </div>
      </div>
    </>
  );
}

function Question({ title, children }: { title: string; children: ReactNode }) {
  return (
    <details className="group border-b border-border py-4">
      <summary className="flex cursor-pointer list-none items-center gap-2 font-semibold [&::-webkit-details-marker]:hidden">
        <CaretRightIcon aria-hidden="true" className="size-3 group-open:rotate-90" weight="bold" />
        {title}
      </summary>
      <p className="mt-4">{children}</p>
    </details>
  );
}
