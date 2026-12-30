import { Message, SearchPalette } from "@byearlybird/ui";
import { useRef, useState } from "react";

type Hit = { url: string; title: string; page: string; excerptHtml: string };

/** The part of Pagefind's browser API that this uses: https://pagefind.app/docs/api/ */
type Pagefind = {
  debouncedSearch(query: string): Promise<{ results: { data(): Promise<PagefindPage> }[] } | null>;
};
type PagefindPage = {
  meta: { title: string };
  sub_results: { title: string; url: string; excerpt: string }[];
};

const NO_HITS: Hit[] = [];
const MAX_PAGES = 6;
const MAX_HITS_PER_PAGE = 3;

// Pagefind writes this file into the built site, so it is not there for the bundler to find, and
// `astro dev` has no search.
const PAGEFIND_URL = "/pagefind/pagefind.js";
let pagefind: Promise<Pagefind> | undefined;

/** `undefined` when a later search has replaced this one. */
async function findHits(query: string): Promise<Hit[] | undefined> {
  pagefind ??= (import(/* @vite-ignore */ PAGEFIND_URL) as Promise<Pagefind>).catch((error) => {
    pagefind = undefined; // So that the next search tries again.
    throw error;
  });
  const found = await (await pagefind).debouncedSearch(query);
  if (!found) return undefined;
  const pages = await Promise.all(found.results.slice(0, MAX_PAGES).map((result) => result.data()));
  return pages.flatMap((page) =>
    page.sub_results.slice(0, MAX_HITS_PER_PAGE).map((hit) => ({
      url: hit.url,
      title: hit.title,
      page: page.meta.title,
      excerptHtml: hit.excerpt,
    })),
  );
}

type Results =
  | { kind: "idle" }
  | { kind: "found"; hits: Hit[] }
  | { kind: "empty"; query: string }
  | { kind: "failed" };

const IDLE: Results = { kind: "idle" };

function messageFor(results: Results): string | null {
  switch (results.kind) {
    case "idle":
    case "found":
      return null;
    case "empty":
      return `Nothing found for “${results.query}”.`;
    case "failed":
      return "Search could not load. It works only in the built site.";
    default:
      return results satisfies never;
  }
}

type DocsSearchProps = { open: boolean; onOpenChange: (open: boolean) => void };

export function DocsSearch({ open, onOpenChange }: DocsSearchProps) {
  const [search, setSearch] = useState("");
  const [results, setResults] = useState<Results>(IDLE);
  const latestSearch = useRef("");
  const message = messageFor(results);

  async function onSearchChange(query: string) {
    setSearch(query);
    latestSearch.current = query;
    if (query.trim() === "") return setResults(IDLE);
    // The last hits stay up until the next ones are in.
    setResults((shown) => (shown.kind === "found" ? shown : IDLE));
    try {
      const found = await findHits(query);
      if (!found || latestSearch.current !== query) return;
      setResults(found.length > 0 ? { kind: "found", hits: found } : { kind: "empty", query });
    } catch {
      if (latestSearch.current !== query) return;
      setResults({ kind: "failed" });
    }
  }

  return (
    <SearchPalette
      open={open}
      onOpenChange={onOpenChange}
      label="Search the docs"
      search={search}
      onSearchChange={(query) => void onSearchChange(query)}
      items={results.kind === "found" ? results.hits : NO_HITS}
      itemKey={(hit) => hit.url}
      onChoose={(hit) => {
        onOpenChange(false);
        location.assign(hit.url);
      }}
      renderItem={(hit) => (
        <span className="flex min-w-0 flex-col gap-0.5">
          <span className="text-control text-text">
            {hit.title}
            {hit.page !== hit.title && <span className="text-text-muted"> · {hit.page}</span>}
          </span>
          {/* Pagefind escapes the text of the page and adds only <mark>. */}
          <span
            className="line-clamp-2 text-label text-text-muted [&_mark]:bg-transparent [&_mark]:font-bold [&_mark]:text-accent"
            dangerouslySetInnerHTML={{ __html: hit.excerptHtml }}
          />
        </span>
      )}
    >
      {message && (
        <Message tone="muted" className="px-4 py-4">
          {message}
        </Message>
      )}
    </SearchPalette>
  );
}
