import { cloudflare } from "@cloudflare/vite-plugin";
import react from "@vitejs/plugin-react";
import { defineConfig, lazyPlugins } from "vite-plus";

export default defineConfig({
  plugins: lazyPlugins(() => [react(), cloudflare()]),
  worker: { format: "es" },
  // For the tunnel in the README.
  server: { allowedHosts: [".trycloudflare.com"] },
});
