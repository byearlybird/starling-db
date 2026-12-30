// `Bun.markdown` is marked unstable, and src/markdown.tsx looks for the exact HTML that it writes
// for headings and cautions.
import { expect, test } from "bun:test";
import { renderPage } from "../src/markdown";

const render = (body: string) => renderPage(`---\ntitle: Title\ndescription: About\n---\n${body}`);

test("reads the front matter", () => {
  expect(render("Text.")).toMatchObject({ title: "Title", description: "About" });
});

test("gives each heading an ID and a link, and lists it", () => {
  const { html, headings } = render("## 1. Open `db`\n\n### What a sync sends\n");
  expect(html).toContain(
    '<h2 id="1-open-db"><a href="#1-open-db">1. Open <code>db</code></a></h2>',
  );
  expect(headings).toEqual([
    { level: 2, id: "1-open-db", html: "1. Open <code>db</code>" },
    { level: 3, id: "what-a-sync-sends", html: "What a sync sends" },
  ]);
});

test("turns a caution into a box", () => {
  const { html } = render("> [!CAUTION]\n> Read **this**.\n>\n> And this.\n");
  expect(html).toMatch(
    /<aside class="caution">.*Caution<\/p><p>Read <strong>this<\/strong>\.<\/p>/s,
  );
  expect(html).toContain("<p>And this.</p>\n</aside>");
  expect(html).not.toContain("[!CAUTION]");
});

test("puts each code block in its place", () => {
  const { html } = render(
    'Before.\n\n```ts title="main.ts"\nconst a = "<b>";\n\nrun();\n```\n\nBetween.\n\n```ts snippet="page#worker"\n```\n',
  );
  const text = html.replace(/<[^>]+>/g, "");
  expect(text).toMatch(
    /Before\.\s*main\.tsconst a = "&#x3C;b>";\s*run\(\);\s*Between\.\s*const worker = /,
  );
  expect(html).not.toContain("<!--code");
});

test("refuses a snippet that is not there", () => {
  expect(() => render('```ts snippet="page#missing"\n```\n')).toThrow('no snippet "page#missing"');
});

test("curls quotes in text, but not in code or links", () => {
  const { html } = render(`It's "so" ("yes"), \`"busy"\` and [a "link"](/a/?b='c').`);
  expect(html).toBe(
    `<p>It’s “so” (“yes”), <code>&quot;busy&quot;</code> and <a href="/a/?b=&#x27;c&#x27;">a “link”</a>.</p>\n`,
  );
});
