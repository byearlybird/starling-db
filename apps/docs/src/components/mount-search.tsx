import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { DocsSearch } from "./docs-search";

const root = createRoot(document.body.appendChild(document.createElement("div")));
let open = false;

function render() {
  root.render(<DocsSearch open={open} onOpenChange={setOpen} />);
}

function setOpen(next: boolean) {
  open = next;
  render();
}

export function toggleSearch() {
  setOpen(!open);
}

// Mounted closed first, so that the first opening has its transition.
flushSync(render);
