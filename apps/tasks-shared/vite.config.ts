import { cloudflare } from "@cloudflare/vite-plugin";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react(), cloudflare()],
  worker: { format: "es" },
  // Needed for the tunnel that the README describes.
  server: { allowedHosts: [".trycloudflare.com"] },
});
