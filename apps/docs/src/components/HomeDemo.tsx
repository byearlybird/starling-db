import { SegmentedControl, SegmentedControlItem } from "@byearlybird/ui";
import { useState } from "react";
import { AgentsDemo } from "./AgentsDemo";
import { SyncDemo } from "./SyncDemo";

type Demo = "devices" | "agents";

export function HomeDemo() {
  const [shown, setShown] = useState<Demo>("devices");
  // The agents' databases open only when that demo is first shown.
  const [agentsOpened, setAgentsOpened] = useState(false);

  function show(demo: Demo) {
    setShown(demo);
    if (demo === "agents") setAgentsOpened(true);
  }

  return (
    <div className="not-content my-12 flex flex-col items-center gap-6">
      <SegmentedControl aria-label="Demo" value={shown} onValueChange={show}>
        <SegmentedControlItem value="devices">Devices</SegmentedControlItem>
        <SegmentedControlItem value="agents">Agents</SegmentedControlItem>
      </SegmentedControl>
      {/* Both share one grid cell, so going back to a demo does not move the page. */}
      <div className="grid w-full *:col-start-1 *:row-start-1">
        <div className={shown === "devices" ? "" : "invisible"}>
          <SyncDemo />
        </div>
        {agentsOpened && (
          <div className={shown === "agents" ? "" : "invisible"}>
            <AgentsDemo />
          </div>
        )}
      </div>
    </div>
  );
}
