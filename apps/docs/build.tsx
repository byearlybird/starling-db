import { basename, dirname, resolve } from "node:path";
import { $ } from "bun";
import tailwind from "bun-plugin-tailwind";
import * as pagefind from "pagefind";
import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { ButtonLink } from "@byearlybird/ui";
import { Hero } from "./src/components/hero";
import { Home } from "./src/components/home";
import type { NavGroup } from "./src/components/docs-nav";
import { type Assets, DocsLayout, WideLayout } from "./src/components/layout";
import { PageLink } from "./src/components/page-link";
import { renderPage } from "./src/markdown";
import { PAGE_GROUPS, SITE_URL } from "./src/site";

const root = import.meta.dir;
const dist = `${root}/dist`;

await $`rm -rf ${dist}`;
await $`cp -r ${root}/public ${dist}`;
await writePages(await buildAssets());
await writeSearchIndex();

/** Writes a file under /assets with a hash of its content in its name, and returns its URL. */
async function writeAsset(name: string, content: string | Uint8Array): Promise<string> {
  const url = `/assets/${name.replace(/\.\w+$/, `-${Bun.hash(content).toString(36)}$&`)}`;
  await Bun.write(dist + url, content);
  return url;
}

async function buildAssets(): Promise<Assets> {
  const workers = await buildDemoWorkers();
  const scripts = await Bun.build({
    entrypoints: [`${root}/src/client/page.ts`],
    outdir: `${dist}/assets`,
    naming: "[name]-[hash].[ext]",
    minify: true,
    splitting: true,
    define: {
      SYNC_DEMO_WORKER: JSON.stringify(`${workers}/sync-demo-worker.js`),
      AGENTS_HOME_WORKER: JSON.stringify(`${workers}/agents-home-worker.js`),
    },
  });
  const script = scripts.outputs.find((output) => output.kind === "entry-point")!;

  const fonts: string[] = [];
  const styles = await Bun.build({
    entrypoints: [`${root}/src/styles/site.css`],
    minify: true,
    plugins: [
      tailwind,
      {
        // The bundler would put the fonts inside the stylesheet.
        name: "fonts",
        setup(build) {
          build.onResolve({ filter: /\.woff2$/ }, async ({ path, importer }) => {
            const font = Bun.file(resolve(dirname(importer), path));
            const url = await writeAsset(basename(path), await font.bytes());
            // Above the fold. Without a preload, the page draws in a fallback font first.
            if (/^(besley|schibsted-grotesk)-latin-wght/.test(basename(path))) fonts.push(url);
            return { path: url, external: true };
          });
        },
      },
    ],
  });
  const css = await writeAsset("site.css", await styles.outputs[0]!.text());
  return { css, script: script.path.slice(dist.length), fonts: fonts.sort() };
}

/**
 * Writes the demo's workers and the wasm file they load, and returns the URL of their directory. The
 * workers look for the wasm file beside them, by its own name, so the hash is in the directory's.
 */
async function buildDemoWorkers(): Promise<string> {
  const { outputs } = await Bun.build({
    entrypoints: ["sync-demo-worker", "agents-home-worker"].map(
      (name) => `${root}/src/components/${name}.ts`,
    ),
    minify: true,
  });
  const wasm = Bun.file(Bun.resolveSync("@byearlybird/starling-db/starling-db_bg.wasm", root));
  const content = await new Blob([...outputs, wasm]).bytes();
  const url = `/assets/demo-${Bun.hash(content).toString(36)}`;
  for (const worker of outputs) await Bun.write(`${dist}${url}/${basename(worker.path)}`, worker);
  await Bun.write(`${dist}${url}/starling-db_bg.wasm`, wasm);
  return url;
}

async function writePages(assets: Assets) {
  const pages = await Promise.all(PAGE_GROUPS.flatMap((group) => group.slugs).map(readPage));
  const nav: NavGroup[] = PAGE_GROUPS.map(({ label, slugs }) => ({
    label,
    pages: pages.filter((page) => slugs.includes(page.slug)),
  }));

  await writeHtml(
    "index.html",
    <WideLayout
      title={null}
      description="Sync everywhere. Surrender nothing. The embedded database for apps and agents."
      path="/"
      assets={assets}
      nav={nav}
    >
      <Home />
    </WideLayout>,
  );
  await writeHtml(
    "404.html",
    <WideLayout title="404" description="Page not found." path={null} assets={assets} nav={nav}>
      <Hero title="404" tagline="Page not found. Check the URL or try using the search bar.">
        <ButtonLink href="/">Go to the home page</ButtonLink>
      </Hero>
    </WideLayout>,
  );
  for (const [index, page] of pages.entries()) {
    const { slug, title, description, path, html, headings } = page;
    const previous = pages[index - 1];
    const next = pages[index + 1];
    await writeHtml(
      `${slug}/index.html`,
      <DocsLayout
        title={title}
        description={description}
        path={path}
        assets={assets}
        nav={nav}
        headings={headings}
      >
        <article
          className="prose"
          dangerouslySetInnerHTML={{ __html: `<h1>${Bun.escapeHTML(title)}</h1>${html}` }}
        />
        <nav
          aria-label="Previous and next page"
          data-pagefind-ignore
          className="mt-24 grid gap-4 sm:grid-cols-2 print:hidden"
        >
          {previous && <PageLink direction="prev" href={previous.path} label={previous.title} />}
          {next && <PageLink direction="next" href={next.path} label={next.title} />}
        </nav>
      </DocsLayout>,
    );
  }

  await writeSitemap(["/", ...pages.map((page) => page.path)]);
}

async function readPage(slug: string) {
  const source = await Bun.file(`${root}/src/pages/${slug}.md`).text();
  return { slug, path: `/${slug}/`, ...renderPage(source) };
}

async function writeSitemap(paths: string[]) {
  const urls = paths.map((path) => `<url><loc>${SITE_URL}${path}</loc></url>`).join("");
  await Bun.write(
    `${dist}/sitemap.xml`,
    `<?xml version="1.0" encoding="UTF-8"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">${urls}</urlset>`,
  );
}

async function writeHtml(path: string, page: ReactNode) {
  await Bun.write(`${dist}/${path}`, `<!doctype html>${renderToStaticMarkup(page)}`);
}

async function writeSearchIndex() {
  const { index, errors } = await pagefind.createIndex();
  if (!index) throw new Error(errors.join("\n"));
  await index.addDirectory({ path: dist });
  await index.writeFiles({ outputPath: `${dist}/pagefind` });
  await pagefind.close();
}
