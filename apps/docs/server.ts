// Serves the built site: `bun run --filter docs build`, then `bun run --filter docs start`.
const COMPRESSIBLE = /\.(css|html|js|json|svg|wasm|xml)$/;

type SiteFile = {
  content: Uint8Array<ArrayBuffer>;
  /** Null for images and fonts, which are compressed already. */
  gzipped: Uint8Array<ArrayBuffer> | null;
  type: string;
  etag: string;
};

const site = await loadSite(`${import.meta.dir}/dist`);
const notFoundPage = site.get("/404.html");
if (notFoundPage === undefined) throw new Error("dist has no 404.html. Build the site first.");

const server = Bun.serve({
  port: Number(process.env.PORT ?? 4321),
  development: false,
  fetch(request) {
    const { pathname, search } = new URL(request.url);
    const file = site.get(pathname.endsWith("/") ? `${pathname}index.html` : pathname);
    if (file !== undefined) return answerWith(file, request, 200, cacheControl(pathname));
    if (site.has(`${pathname}/index.html`)) {
      return new Response(null, { status: 307, headers: { location: `${pathname}/${search}` } });
    }
    return answerWith(notFoundPage, request, 404, "no-cache");
  },
});

console.log(`The docs are at ${server.url}`);

async function loadSite(directory: string): Promise<Map<string, SiteFile>> {
  const files = new Map<string, SiteFile>();
  for await (const path of new Bun.Glob("**/*").scan(directory)) {
    const file = Bun.file(`${directory}/${path}`);
    const content = await file.bytes();
    files.set(`/${path}`, {
      content,
      gzipped: COMPRESSIBLE.test(path) ? Bun.gzipSync(content) : null,
      type: file.type,
      // Weak, as the gzipped file shares it.
      etag: `W/"${Bun.hash(content).toString(36)}"`,
    });
  }
  return files;
}

/** build.tsx puts a content hash in every file name under /assets/, so a file there never changes. */
function cacheControl(pathname: string): string {
  return pathname.startsWith("/assets/") ? "public, max-age=31536000, immutable" : "no-cache";
}

function answerWith(file: SiteFile, request: Request, status: number, caching: string): Response {
  const headers = new Headers({
    "content-type": file.type,
    "cache-control": caching,
    etag: file.etag,
    vary: "accept-encoding",
  });
  if (status === 200 && request.headers.get("if-none-match") === file.etag) {
    return new Response(null, { status: 304, headers });
  }
  const acceptsGzip = request.headers.get("accept-encoding")?.includes("gzip") ?? false;
  if (file.gzipped === null || !acceptsGzip) return new Response(file.content, { status, headers });
  headers.set("content-encoding", "gzip");
  return new Response(file.gzipped, { status, headers });
}
