import { defineRailway, github, project, service } from "railway/iac";

// Applied with `railway config apply`, not by pushing. Anything in the linked project that isn't
// declared here gets deleted, so give it its own project.
export default defineRailway(() => {
  const docs = service("docs", {
    source: github("byearlybird/starling-db", { branch: "main" }),
    build: { builder: "DOCKERFILE", dockerfilePath: "apps/docs/Dockerfile" },
    healthcheck: "/",
  });

  return project("starling-db", { resources: [docs] });
});
