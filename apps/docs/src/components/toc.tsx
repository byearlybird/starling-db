import { CaretRightIcon } from "@phosphor-icons/react/dist/ssr";
import type { Heading } from "../markdown";

type TocProps = { headings: Heading[] };

/** On this page, as a column beside the text. src/client/page.ts marks the current section. */
export function TocColumn({ headings }: TocProps) {
  return (
    <nav
      aria-labelledby="toc-title"
      className="sticky top-(--header-height) hidden max-h-[calc(100dvh-var(--header-height))] w-(--sidebar-width) self-start overflow-y-auto p-4 toc:block"
    >
      <h2 id="toc-title" className="mb-2 text-[1.125rem] leading-[1.2] font-semibold">
        On this page
      </h2>
      <TocLinks headings={headings} className="rounded-sm px-2 py-1 leading-tight" />
    </nav>
  );
}

/** On this page, as a bar under the header, for a screen with no room for the column. */
export function TocBar({ headings }: TocProps) {
  return (
    <nav
      aria-label="On this page"
      className="vellum-flush sticky top-(--header-height) z-10 toc:hidden"
    >
      <details data-toc-bar className="group">
        <summary className="flex h-(--toc-bar-height) cursor-pointer list-none items-center gap-2 px-4 text-label [&::-webkit-details-marker]:hidden">
          <span className="flex shrink-0 items-center gap-4 rounded-lg border border-border bg-bg py-2 pr-2 pl-3 group-open:border-accent hover:border-border-strong">
            On this page
            <CaretRightIcon className="size-4 p-px group-open:rotate-90" weight="bold" />
          </span>
          <span data-toc-current className="truncate">
            Overview
          </span>
        </summary>
        <div className="absolute inset-x-0 max-h-[60dvh] overflow-y-auto border-y border-border bg-bg">
          <TocLinks headings={headings} className="border-b border-border px-4 py-2" />
        </div>
      </details>
    </nav>
  );
}

function TocLinks({ headings, className }: TocProps & { className: string }) {
  const links = [{ level: 2, id: "top", html: "Overview" }, ...headings];
  return (
    <ul data-toc>
      {links.map(({ level, id, html }) => (
        <li key={id}>
          <a
            href={`#${id}`}
            className={`block text-label tracking-normal text-text-muted no-underline hover:text-text aria-[current=true]:text-accent ${className} ${level === 3 ? "ms-4" : ""}`}
            dangerouslySetInnerHTML={{ __html: html }}
          />
        </li>
      ))}
    </ul>
  );
}
