import { Button, ButtonLink } from "@byearlybird/ui";
import { ListIcon, MagnifyingGlassIcon, XIcon } from "@phosphor-icons/react/dist/ssr";
import type { ReactNode } from "react";
import type { Heading } from "../markdown";
import { GITHUB_URL, SITE_NAME, SITE_URL } from "../site";
import { DocsNav, type NavGroup } from "./docs-nav";
import { ThemeSelect } from "./theme-select";
import { TocBar, TocColumn } from "./toc";

export type Assets = { css: string; script: string; fonts: string[] };

type LayoutProps = {
  /** Null on a page with no title of its own. */
  title: string | null;
  description: string;
  /** Null on a page that search engines should leave out. */
  path: string | null;
  assets: Assets;
  nav: NavGroup[];
  children: ReactNode;
};

// Runs before the page is drawn, so that a chosen theme does not flash. Reading localStorage throws
// where the browser blocks storage.
const APPLY_THEME = `try{const t=localStorage.getItem("theme");if(t)document.documentElement.dataset.theme=t}catch{}`;

type DocumentProps = LayoutProps & { hasSidebar: boolean };

function Document(props: DocumentProps) {
  const { title, description, path, assets, nav, hasSidebar, children } = props;
  return (
    <html lang="en">
      <head>
        <meta charSet="utf-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1" />
        {assets.fonts.map((href) => (
          <link key={href} rel="preload" href={href} as="font" type="font/woff2" crossOrigin="" />
        ))}
        <link rel="stylesheet" href={assets.css} />
        <script dangerouslySetInnerHTML={{ __html: APPLY_THEME }} />
        <title>{title === null ? SITE_NAME : `${title} | ${SITE_NAME}`}</title>
        <meta name="description" content={description} />
        <link rel="icon" href="/favicon.svg" type="image/svg+xml" />
        {path === null ? (
          <meta name="robots" content="noindex" />
        ) : (
          <>
            <link rel="canonical" href={SITE_URL + path} />
            <link rel="sitemap" href="/sitemap.xml" />
            <meta property="og:url" content={SITE_URL + path} />
          </>
        )}
        <meta property="og:title" content={title ?? SITE_NAME} />
        <meta property="og:description" content={description} />
        <meta property="og:type" content="article" />
        <meta property="og:site_name" content={SITE_NAME} />
        <script type="module" src={assets.script} />
      </head>
      <body>
        <a
          href="#content"
          className="fixed top-3 left-3 z-30 -translate-y-20 rounded-detail bg-surface px-4 py-2 focus:translate-y-0"
        >
          Skip to content
        </a>
        <Header hasSidebar={hasSidebar} />
        <Menu nav={nav} currentPath={path} hasSidebar={hasSidebar} />
        {children}
      </body>
    </html>
  );
}

function Header({ hasSidebar }: { hasSidebar: boolean }) {
  // With a sidebar, the search button lines up with the text below it.
  const columns = hasSidebar
    ? "sidebar:grid-cols-[calc(var(--sidebar-width)-0.5rem)_1fr_auto] toc:grid-cols-[calc(100%-var(--text-width)-max(var(--sidebar-width),(100%-var(--text-width)+3rem)/2))_1fr_auto]"
    : "sidebar:grid-cols-[auto_1fr_auto] sidebar:gap-x-7";
  return (
    <header
      className={`vellum-flush edge-on-scroll sticky top-0 z-20 grid h-(--header-height) grid-cols-[1fr_auto_auto] items-center gap-x-4 px-4 sidebar:gap-x-0 sidebar:px-6 print:static ${columns}`}
    >
      <SiteTitle />
      <Button
        id="docs-search"
        intent="secondary"
        size="sm"
        aria-label="Search"
        className="justify-self-start sidebar:w-52 sidebar:justify-start toc:w-72 print:hidden"
      >
        <MagnifyingGlassIcon />
        <span className="text-text-muted max-sidebar:hidden">Search</span>
        <kbd className="ms-auto font-sans text-caption text-text-muted max-sidebar:hidden">⌘K</kbd>
      </Button>
      <button
        type="button"
        popoverTarget="menu"
        aria-label="Menu"
        className="group grid size-8 cursor-pointer place-items-center sidebar:hidden print:hidden"
      >
        <ListIcon className="menu-closed size-4" weight="bold" />
        <XIcon className="menu-open size-4" weight="bold" />
      </button>
      <div className="flex items-center gap-4 max-sidebar:hidden print:hidden">
        {/* A narrow screen has the pages of the docs in its menu instead. */}
        <a
          href="/typescript/quickstart/"
          aria-current={hasSidebar}
          className="rounded-control px-3 py-2 text-control text-text-muted no-underline hover:text-text aria-[current=true]:bg-surface-hover aria-[current=true]:text-text"
        >
          Docs
        </a>
        <SiteLinks />
      </div>
    </header>
  );
}

type MenuProps = { nav: NavGroup[]; currentPath: string | null; hasSidebar: boolean };

/** The sidebar. On a narrow screen it is a popover that covers the page. */
function Menu({ nav, currentPath, hasSidebar }: MenuProps) {
  return (
    <div
      id="menu"
      popover="auto"
      className={`fixed inset-x-0 top-(--header-height) bottom-0 m-0 h-auto w-full overflow-y-auto bg-bg p-4 text-text print:hidden sidebar:w-(--sidebar-width) sidebar:pr-8 ${hasSidebar ? "sidebar:block" : "sidebar:hidden"}`}
    >
      <DocsNav groups={nav} currentPath={currentPath} />
      <div className="flex items-center justify-between border-t border-border pt-4 sidebar:hidden">
        <SiteLinks />
      </div>
    </div>
  );
}

function SiteLinks() {
  return (
    <>
      <ButtonLink href={GITHUB_URL} aria-label="GitHub" intent="ghost" size="icon">
        <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M12 .3a12 12 0 0 0-3.8 23.38c.6.12.83-.26.83-.57L9 21.07c-3.34.72-4.04-1.61-4.04-1.61-.55-1.39-1.34-1.76-1.34-1.76-1.08-.74.09-.73.09-.73 1.2.09 1.83 1.24 1.83 1.24 1.08 1.83 2.81 1.3 3.5 1 .1-.78.42-1.31.76-1.61-2.67-.3-5.47-1.33-5.47-5.93 0-1.31.47-2.38 1.24-3.22-.14-.3-.54-1.52.1-3.18 0 0 1-.32 3.3 1.23a11.5 11.5 0 0 1 6 0c2.28-1.55 3.29-1.23 3.29-1.23.64 1.66.24 2.88.12 3.18a4.65 4.65 0 0 1 1.23 3.22c0 4.61-2.8 5.63-5.48 5.92.42.36.81 1.1.81 2.22l-.01 3.29c0 .31.2.69.82.57A12 12 0 0 0 12 .3Z" />
        </svg>
      </ButtonLink>
      <div className="h-8 border-s border-border max-sidebar:hidden" />
      <ThemeSelect />
    </>
  );
}

function SiteTitle() {
  return (
    <a
      href="/"
      className="flex items-center gap-2.5 whitespace-nowrap font-title text-heading font-medium text-text no-underline"
    >
      {/* Two wings that meet: a bird in flight, and two copies that merge. favicon.svg draws the same path. */}
      <svg
        className="text-accent"
        viewBox="0 0 24 16"
        width="27"
        height="18"
        fill="none"
        stroke="currentColor"
        strokeWidth="3.5"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <path d="M2 3c5.5 0 8.6 3.4 10 10c1.4-6.6 4.5-10 10-10" />
      </svg>
      <span translate="no">{SITE_NAME}</span>
    </a>
  );
}

/** A page of the docs, with the sidebar on its left and its headings on its right. */
export function DocsLayout(props: LayoutProps & { headings: Heading[] }) {
  const { headings, children, ...rest } = props;
  return (
    <Document {...rest} hasSidebar>
      <div className="sidebar:ps-(--sidebar-width) print:ps-0">
        <TocBar headings={headings} />
        <div className="toc:grid toc:grid-cols-[minmax(0,1fr)_max(var(--sidebar-width),(100%+var(--sidebar-width)-var(--text-width))/2)]">
          <main id="content" data-pagefind-body className="px-4 pt-6 pb-12 toc:px-6">
            <div className="max-w-(--text-width) toc:ms-auto">{children}</div>
          </main>
          <TocColumn headings={headings} />
        </div>
      </div>
    </Document>
  );
}

/** A page that uses the whole width. It has the menu only on a narrow screen. */
export function WideLayout({ children, ...rest }: LayoutProps) {
  return (
    <Document {...rest} hasSidebar={false}>
      <main id="content" data-pagefind-body className="px-4 py-6 toc:px-6">
        <div className="mx-auto max-w-[67.5rem]">{children}</div>
      </main>
    </Document>
  );
}
