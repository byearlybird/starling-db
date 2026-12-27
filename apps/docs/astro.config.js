import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";

export default defineConfig({
  site: "https://starlingdb.dev",
  // The guides to building a web app moved to Sync with the packages they use.
  redirects: {
    "/guides/web": "https://github.com/byearlybird/sync/blob/main/libs/client/README.md",
    "/guides/web/javascript":
      "https://github.com/byearlybird/sync/blob/main/libs/client/src/worker/README.md",
    "/guides/web/multiple-databases":
      "https://github.com/byearlybird/sync/blob/main/libs/client/src/worker/README.md",
    "/guides/web/react":
      "https://github.com/byearlybird/sync/blob/main/libs/client/src/react/README.md",
  },
  integrations: [
    starlight({
      title: "StarlingDB",
      logo: {
        light: "./src/assets/starlingdb-mark.svg",
        dark: "./src/assets/starlingdb-mark-dark.svg",
      },
      customCss: ["./src/styles/starling-mono.css"],
      routeMiddleware: "./src/routeData.js",
      components: {
        Head: "./src/components/Head.astro",
        Hero: "./src/components/Hero.astro",
      },
      sidebar: [
        { label: "Start", items: ["typescript/quickstart", "typescript/records"] },
        { label: "Guides", items: ["guides/server", "agents"] },
        { label: "How it works", items: ["merging", "files", "compared-with-sqlite"] },
      ],
      social: [
        { icon: "github", label: "GitHub", href: "https://github.com/byearlybird/starlingdb" },
      ],
      expressiveCode: {
        // The two themes with almost no colour. The design system has one hue, and keeps it for
        // errors.
        themes: ["min-dark", "min-light"],
        styleOverrides: {
          borderRadius: "0",
          codeBackground: "var(--paper-sunk)",
          frames: { frameBoxShadowCssValue: "none" },
        },
      },
    }),
  ],
  vite: {
    // The landing page's demo runs StarlingDB in a module worker. The worker loads its wasm by URL.
    worker: { format: "es" },
    // Starlight's tabs use satteri. Its native part cannot be found once it is bundled into a page.
    // So it is left out of the bundle, and this app must list it as a dependency to find it.
    environments: { prerender: { resolve: { external: ["satteri"] } } },
  },
});
