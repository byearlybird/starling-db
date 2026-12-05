import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";

export default defineConfig({
  site: "https://starlingdb.dev",
  integrations: [
    starlight({
      title: "StarlingDB",
      logo: {
        light: "./src/assets/starlingdb-mark.svg",
        dark: "./src/assets/starlingdb-mark-dark.svg",
      },
      customCss: ["./src/styles/starling-mono.css"],
      routeMiddleware: "./src/routeData.js",
      sidebar: [
        { label: "TypeScript", items: ["typescript/quickstart", "typescript/records"] },
        {
          label: "Rust",
          items: [
            "rust/quickstart",
            "rust/records",
            { label: "API on docs.rs", link: "https://docs.rs/starlingdb" },
          ],
        },
        { label: "How it works", items: ["merging", "files"] },
        { label: "Guides", items: ["agents"] },
        { label: "Tools", items: ["editor"] },
      ],
      social: [
        { icon: "github", label: "GitHub", href: "https://github.com/byearlybird/starlingdb" },
      ],
      expressiveCode: {
        // The two themes with next to no colour, as the design system has one hue and saves it for errors.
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
    // The landing page's demo runs StarlingDB in a module worker, which loads its wasm by URL.
    worker: { format: "es" },
    // Starlight's tabs use satteri, whose native part cannot be found once it is bundled into a
    // page. Left out of the bundle, it must be a dependency of this app to be found at all.
    environments: { prerender: { resolve: { external: ["satteri"] } } },
  },
});
