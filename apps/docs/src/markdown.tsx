import { TriangleAlertIcon } from "lucide-react";
import { renderToStaticMarkup } from "react-dom/server";
import { CodeBlock } from "./components/code-block";
import { snippet } from "./snippet";

export type Heading = { level: number; id: string; html: string };
export type Page = { title: string; description: string; html: string; headings: Heading[] };

/**
 * Renders a page: front matter, then GitHub's Markdown, with two additions.
 *
 * - A fence can take a title, and can take its code from a snippet:
 *   ```ts snippet="quickstart#open" title="db-worker.ts"
 * - `> [!CAUTION]` starts a caution, as it does on GitHub.
 */
export function renderPage(source: string): Page {
  const [, frontMatter, body] = source.match(/^---\n([\s\S]*?)\n---\n([\s\S]*)$/) ?? [];
  if (frontMatter === undefined || body === undefined) throw new Error("there is no front matter");
  const { title, description } = Bun.YAML.parse(frontMatter) as Record<string, unknown>;
  if (typeof title !== "string" || typeof description !== "string") {
    throw new Error("the front matter needs a title and a description");
  }

  // Bun's Markdown drops what follows a fence's language, so a comment holds each code block's place
  // until the rest is HTML.
  const codeBlocks: string[] = [];
  const markdown = body.replace(
    /^```(\w+)(.*)\n([\s\S]*?)^```$/gm,
    (_, lang: string, attributes: string, code: string) => {
      codeBlocks.push(renderFence(lang, attributes, code));
      return `<!--code ${codeBlocks.length - 1}-->`;
    },
  );
  const html = withCurlyQuotes(withCautions(Bun.markdown.html(markdown, { headings: true })));
  return {
    title,
    description,
    html: html.replace(/<!--code (\d+)-->/g, (_, index: string) => codeBlocks[Number(index)]!),
    headings: findHeadings(html),
  };
}

function renderFence(lang: string, attributes: string, code: string): string {
  const { snippet: reference, title } = Object.fromEntries(
    [...attributes.matchAll(/(\w+)="([^"]*)"/g)].map(([, name, value]) => [name, value]),
  ) as Record<string, string | undefined>;
  return renderToStaticMarkup(
    <CodeBlock lang={lang} title={title} code={reference ? snippet(reference) : code.trimEnd()} />,
  );
}

function withCautions(html: string): string {
  const title = renderToStaticMarkup(
    <p className="caution-title">
      <TriangleAlertIcon aria-hidden="true" className="stroke-2" />
      Caution
    </p>,
  );
  return html.replace(
    /<blockquote>\n<p>\[!CAUTION\]\n([\s\S]*?)<\/blockquote>/g,
    (_, content: string) => `<aside class="caution">${title}<p>${content}</aside>`,
  );
}

/** Turns straight quotes into curly ones, outside tags and code. */
function withCurlyQuotes(html: string): string {
  let before = " ";
  return html.replace(/<code>[\s\S]*?<\/code>|<[^>]*>|[^<]+/g, (part) => {
    if (part.startsWith("<")) {
      if (part.startsWith("<code>")) before = "x";
      return part;
    }
    const text = part
      .replaceAll("&quot;", '"')
      .replace(/["']/g, (quote, index: number, whole: string) => {
        const opens = /[\s([]/.test(index === 0 ? before : whole[index - 1]!);
        if (quote === '"') return opens ? "“" : "”";
        return opens ? "‘" : "’";
      });
    before = text.at(-1)!;
    return text;
  });
}

function findHeadings(html: string): Heading[] {
  return [...html.matchAll(/<h([23]) id="([^"]*)"><a [^>]*>([\s\S]*?)<\/a><\/h\1>/g)].map(
    ([, level, id, content]) => ({ level: Number(level), id: id!, html: content! }),
  );
}
