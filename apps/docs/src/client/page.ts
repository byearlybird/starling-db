const root = document.documentElement;

setUpSearch();
setUpThemeSelects();
setUpMenu();
setUpToc();
setUpCopyButtons();
setUpDemo();

function setUpSearch() {
  // React and the palette are most of the site's JavaScript, so they load once a reader reaches for
  // search.
  const loadSearch = () => import("../components/mount-search");
  const toggleSearch = async () => (await loadSearch()).toggleSearch();

  const button = document.querySelector("#docs-search");
  button?.addEventListener("pointerenter", loadSearch, { once: true });
  button?.addEventListener("focus", loadSearch, { once: true });
  button?.addEventListener("click", toggleSearch);
  window.addEventListener("keydown", (event) => {
    const isShortcut = event.key === "k" && (event.metaKey || event.ctrlKey);
    if (!isShortcut) return;
    event.preventDefault();
    void toggleSearch();
  });
}

/** layout.tsx applies a stored theme before the page is drawn. With none, it follows the system. */
function setUpThemeSelects() {
  const selects = document.querySelectorAll<HTMLSelectElement>("[data-theme-select]");
  for (const select of selects) {
    select.value = root.dataset.theme ?? "";
    select.addEventListener("change", () => {
      for (const other of selects) other.value = select.value;
      applyTheme(select.value);
    });
  }
}

function applyTheme(theme: string) {
  if (theme === "") delete root.dataset.theme;
  else root.dataset.theme = theme;
  try {
    if (theme === "") localStorage.removeItem("theme");
    else localStorage.setItem("theme", theme);
  } catch {
    // The browser blocks storage, so the choice lasts for this page only.
  }
}

function setUpMenu() {
  const menu = document.querySelector("#menu");
  menu?.addEventListener("toggle", () => {
    // The menu covers the page, so the page behind it must not take the focus.
    document.querySelector("#content")?.toggleAttribute("inert", menu.matches(":popover-open"));
  });
}

function setUpToc() {
  const bar = document.querySelector<HTMLDetailsElement>("[data-toc-bar]");
  if (!bar) return;
  const barLabel = bar.querySelector("[data-toc-current]");
  const links = document.querySelectorAll<HTMLAnchorElement>("[data-toc] a");
  const headings = [...document.querySelectorAll<HTMLElement>(".prose > :is(h2, h3)[id]")];
  let currentHash: string | undefined;

  function markCurrentHeading() {
    const hash = `#${findCurrentHeading(headings)?.id ?? "top"}`;
    if (hash === currentHash) return;
    currentHash = hash;
    for (const link of links) {
      if (link.hash !== hash) {
        link.removeAttribute("aria-current");
        continue;
      }
      link.setAttribute("aria-current", "true");
      if (barLabel) barLabel.textContent = link.textContent;
    }
  }

  markCurrentHeading();
  window.addEventListener("scroll", markCurrentHeading, { passive: true });
  window.addEventListener("resize", markCurrentHeading);
  document.addEventListener("click", ({ target }) => {
    const isOutside = target instanceof Node && !bar.contains(target);
    const isLink = target instanceof Element && target.closest("a") !== null;
    if (isOutside || isLink) bar.open = false;
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") bar.open = false;
  });
}

function findCurrentHeading(headings: HTMLElement[]): HTMLElement | undefined {
  // The last sections can be too short to ever reach the line below, so the foot of the page counts
  // too.
  const isAtFoot =
    window.scrollY > 0 && window.innerHeight + window.scrollY >= root.scrollHeight - 1;
  if (isAtFoot) return headings.at(-1);
  // A heading is current from just before a link to it would stop the scroll.
  const line = Number.parseFloat(getComputedStyle(root).scrollPaddingTop) + 8;
  return headings.findLast((heading) => heading.getBoundingClientRect().top <= line);
}

function setUpCopyButtons() {
  for (const button of document.querySelectorAll<HTMLButtonElement>("[data-copy]")) {
    const label = button.getAttribute("aria-label")!;
    button.addEventListener("click", async () => {
      const code = button.parentElement!.querySelector("pre")!.textContent;
      await navigator.clipboard.writeText(code);
      button.dataset.copied = "";
      button.setAttribute("aria-label", "Copied");
      setTimeout(() => {
        delete button.dataset.copied;
        button.setAttribute("aria-label", label);
      }, 1500);
    });
  }
}

/** Starts the landing page's demo shortly before it is on the screen. */
function setUpDemo() {
  const demo = document.querySelector("#home-demo");
  if (!demo) return;
  const observer = new IntersectionObserver(
    ([entry]) => {
      if (!entry?.isIntersecting) return;
      observer.disconnect();
      void import("./mount-demo");
    },
    { rootMargin: "200px" },
  );
  observer.observe(demo);
}
