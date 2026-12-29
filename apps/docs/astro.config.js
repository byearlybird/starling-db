import { defineConfig } from "astro/config";
import react from "@astrojs/react";
import starlight from "@astrojs/starlight";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  site: "https://starlingdb.dev",
  // The guides to building a web app are in Starling's repository, with the packages they use.
  redirects: {
    "/guides/web":
      "https://github.com/byearlybird/starling/blob/main/packages/starling-client/README.md",
    "/guides/web/javascript":
      "https://github.com/byearlybird/starling/blob/main/packages/starling-client/src/worker/README.md",
    "/guides/web/multiple-databases":
      "https://github.com/byearlybird/starling/blob/main/packages/starling-client/src/worker/README.md",
    "/guides/web/react":
      "https://github.com/byearlybird/starling/blob/main/packages/starling-client/src/react/README.md",
  },
  integrations: [
    react(),
    starlight({
      title: "StarlingDB",
      customCss: ["./src/styles/theme.css"],
      routeMiddleware: "./src/routeData.js",
      components: {
        Head: "./src/components/Head.astro",
        Hero: "./src/components/Hero.astro",
        Pagination: "./src/components/Pagination.astro",
        Search: "./src/components/Search.astro",
        Sidebar: "./src/components/Sidebar.astro",
        SiteTitle: "./src/components/SiteTitle.astro",
        SocialIcons: "./src/components/SocialIcons.astro",
      },
      sidebar: [
        { label: "Start", items: ["typescript/quickstart", "typescript/records"] },
        { label: "Guides", items: ["guides/server", "agents"] },
        { label: "How it works", items: ["merging", "files", "compared-with-sqlite"] },
      ],
      social: [
        { icon: "github", label: "GitHub", href: "https://github.com/byearlybird/starling-db" },
      ],
      expressiveCode: {
        themes: ["vitesse-dark", "vitesse-light"],
        styleOverrides: {
          borderRadius: "var(--radius-content)",
          borderColor: "var(--color-border)",
          codeBackground: "var(--color-surface)",
          codeFontFamily: "var(--font-mono)",
          frames: {
            frameBoxShadowCssValue: "none",
            editorTabBarBackground: "var(--color-bg)",
            editorTabBarBorderBottomColor: "var(--color-border)",
            editorActiveTabBackground: "var(--color-surface)",
            editorActiveTabIndicatorTopColor: "transparent",
            terminalBackground: "var(--color-surface)",
            terminalTitlebarBackground: "var(--color-surface)",
            terminalTitlebarBorderBottomColor: "var(--color-border)",
          },
        },
      },
    }),
  ],
  vite: {
    plugins: [tailwindcss()],
    // The landing page's demo runs StarlingDB in a module worker. The worker loads its wasm by URL.
    worker: { format: "es" },
    // Starlight's tabs use satteri. Its native part cannot be found once it is bundled into a page.
    // So it is left out of the bundle, and this app must list it as a dependency to find it.
    environments: { prerender: { resolve: { external: ["satteri"] } } },
  },
});
