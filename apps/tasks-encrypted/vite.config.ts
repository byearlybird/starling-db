import { cloudflare } from "@cloudflare/vite-plugin";
import react from "@vitejs/plugin-react";
import { defineConfig, lazyPlugins } from "vite-plus";

export default defineConfig({
  plugins: lazyPlugins(() => [react(), cloudflare()]),
  worker: { format: "es" },
  // Needed for the tunnel that the README describes.
  server: { allowedHosts: [".trycloudflare.com"] },
});
