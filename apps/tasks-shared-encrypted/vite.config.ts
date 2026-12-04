import { cloudflare } from "@cloudflare/vite-plugin";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// `cloudflare()` runs the Worker in server/ inside the dev server, so `vite` serves the page and its API.
export default defineConfig({
  plugins: [react(), cloudflare()],
  worker: { format: "es" },
  // So a phone can reach the dev server through a tunnel: see the README.
  server: { allowedHosts: [".trycloudflare.com"] },
});
