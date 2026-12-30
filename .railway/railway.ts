import { defineRailway, github, project, service } from "railway/iac";

// Applied with `railway config apply`, not by pushing. Anything in the linked environment that
// isn't declared here gets deleted, but for what this can't declare: domains, and a Website's type
// and output directory (README.md).
export default defineRailway(() => {
  const docs = service("docs", {
    // Waits for the CI workflow, then deploys
    source: github("byearlybird/starling-db", { branch: "main", checkSuites: true }),
    build: { builder: "RAILPACK", buildCommand: "bun run --filter docs build" },
    replicas: { "us-east4-eqdc4a": 1 },
    cdn: { enabled: true },
  });

  return project("starling-db", { resources: [docs] });
});
