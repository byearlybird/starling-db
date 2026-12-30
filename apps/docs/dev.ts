import { watch } from "node:fs";

const root = import.meta.dir;
const RELOAD = `<script>new WebSocket("ws://" + location.host).onmessage = () => location.reload()</script>`;

const server = Bun.serve({
  port: Number(process.env.PORT ?? 4321),
  async fetch(request, server) {
    if (server.upgrade(request)) return undefined;
    const { pathname } = new URL(request.url);
    const file = Bun.file(`${root}/dist${pathname.replace(/\/$/, "/index.html")}`);
    if (!(await file.exists())) return respondWithPage(Bun.file(`${root}/dist/404.html`), 404);
    if (pathname.endsWith("/")) return respondWithPage(file, 200);
    return new Response(file);
  },
  websocket: {
    open(socket) {
      socket.subscribe("reload");
    },
    message() {},
  },
});

async function respondWithPage(page: Bun.BunFile, status: number) {
  const headers = { "content-type": "text/html; charset=utf-8" };
  return new Response((await page.text()) + RELOAD, { status, headers });
}

let isBuilding = false;
let hasChanged = false;

async function build() {
  hasChanged = true;
  if (isBuilding) return;
  isBuilding = true;
  while (hasChanged) {
    hasChanged = false;
    // In a process of its own, so that it runs the code as it is now.
    const exitCode = await Bun.spawn([process.execPath, `${root}/build.tsx`], {
      stdio: ["ignore", "inherit", "inherit"],
    }).exited;
    if (exitCode === 0) server.publish("reload", "");
  }
  isBuilding = false;
}

for (const directory of ["src", "snippets", "public"]) {
  watch(`${root}/${directory}`, { recursive: true }, () => void build());
}
await build();
console.log(`The docs are at ${server.url}`);
