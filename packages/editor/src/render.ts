// The editor's DOM: what it builds from what it read. Record data goes in as text, never as markup.
// Buttons say what they do in `data-action`, which mount's one click listener reads.
import type { Found, Json, Stamp, Untyped } from "starlingdb/wasm";
import { type FieldText, valueText } from "./edit.js";
import { foldLabel, pageLabel } from "./query.js";

export type Doc = Found<Untyped[string]>;

export type Sidebar = {
  collections: { name: string; count: number }[];
  /** How many changes each bookmark's copy has not been sent. */
  bookmarks: { name: string; unsent: number }[];
  sizeBytes: number;
  root: string | undefined;
};

export type Page = { docs: Doc[]; total: number; deletedIds: string[] };

export function shell(): HTMLElement {
  const root = document.createElement("div");
  root.className = "sde";
  root.innerHTML = `
    <header class="sde-top">
      <span class="sde-source" data-source></span>
      <span class="sde-label" data-unsaved hidden>Changes not downloaded</span>
      <p class="st-sync" data-check role="status"><span class="st-sync-dot"></span><span data-check-text></span></p>
      <button class="st-btn st-btn-sm" type="button" data-action="verify">Verify file</button>
      <button class="st-btn st-btn-sm" type="button" data-action="download">Download file</button>
      <label class="st-btn st-btn-sm sde-open">Merge a copy<input type="file" data-merge /></label>
      <label class="st-btn st-btn-sm sde-open">Open file<input type="file" data-open /></label>
    </header>
    <aside class="sde-side" data-sidebar></aside>
    <section class="sde-main">
      <header class="sde-head">
        <h1 class="sde-title" data-title>No collections</h1>
        <button class="st-btn st-btn-sm" type="button" data-action="add-record">Add record</button>
      </header>
      <form class="sde-query" data-query>
        <label class="sde-filter">
          <span class="sde-label">Filter</span>
          <input class="st-input" name="filter" placeholder='{ "field": "value" }' spellcheck="false" autocomplete="off" />
        </label>
        <label class="sde-sort">
          <span class="sde-label">Sort</span>
          <input class="st-input" name="sortField" placeholder="field" spellcheck="false" autocomplete="off" />
        </label>
        <select class="st-input sde-direction" name="direction" aria-label="Sort direction">
          <option value="asc">Ascending</option>
          <option value="desc">Descending</option>
        </select>
        <button class="st-btn" type="button" data-action="reset">Reset</button>
        <button class="st-btn sde-primary">Find</button>
      </form>
      <p class="sde-error" data-error role="alert" hidden></p>
      <p class="sde-notice" data-notice role="status" hidden></p>
      <div class="sde-bar">
        <span data-range></span>
        <button class="st-btn st-btn-sm st-btn-ghost" type="button" data-action="refresh">Refresh</button>
        <button class="st-btn st-btn-sm" type="button" data-action="page" data-step="-1" aria-label="Previous page">&lsaquo;</button>
        <button class="st-btn st-btn-sm" type="button" data-action="page" data-step="1" aria-label="Next page">&rsaquo;</button>
      </div>
      <ol class="sde-docs" data-docs></ol>
      <details class="sde-deleted" data-deleted hidden>
        <summary class="sde-label" data-deleted-label></summary>
        <p>Deleted records match no filter, and their IDs cannot be used again.</p>
        <ul data-deleted-ids></ul>
      </details>
    </section>`;
  return root;
}

export function showSidebar(sidebar: HTMLElement, data: Sidebar, selected: string | undefined): void {
  const collections = data.collections.map(({ name, count }) => {
    const button = action("collection", "sde-item", [el("span", {}, [name]), el("span", {}, [count.toLocaleString()])]);
    button.dataset.collection = name;
    if (name === selected) button.setAttribute("aria-current", "true");
    return el("li", {}, [button]);
  });
  const bookmarks = data.bookmarks.map(({ name, unsent }) =>
    el("li", { className: "sde-item" }, [el("span", {}, [name]), el("span", {}, [unsent === 0 ? "up to date" : `${unsent} to send`])]),
  );
  sidebar.replaceChildren(
    el("h2", { className: "sde-label" }, ["Collections"]),
    el("ul", {}, collections.length > 0 ? collections : [el("li", { className: "sde-none" }, ["None yet"])]),
    el("h2", { className: "sde-label" }, ["Bookmarks"]),
    el("ul", {}, bookmarks.length > 0 ? bookmarks : [el("li", { className: "sde-none" }, ["None set"])]),
    el("h2", { className: "sde-label" }, ["File"]),
    el("ul", {}, [
      el("li", { className: "sde-item" }, [el("span", {}, ["Size"]), el("span", {}, [formatBytes(data.sizeBytes)])]),
      el("li", { className: "sde-item" }, [el("span", {}, ["Root"]), el("code", { title: data.root ?? "" }, [data.root?.slice(0, 12) ?? "none"])]),
    ]),
  );
}

export function showPage(element: HTMLElement, collection: string | undefined, page: Page, offset: number, deletedShown: number): void {
  find(element, "[data-title]").textContent = collection ?? "No collections";
  find(element, "[data-range]").textContent = pageLabel(offset, page.docs.length, page.total);
  find<HTMLButtonElement>(element, '[data-step="-1"]').disabled = offset === 0;
  find<HTMLButtonElement>(element, '[data-step="1"]').disabled = offset + page.docs.length >= page.total;
  const docs = page.docs.map(card);
  find(element, "[data-docs]").replaceChildren(...(docs.length > 0 ? docs : [el("li", { className: "sde-none" }, ["No records match."])]));
  showDeleted(element, page.deletedIds, deletedShown);
}

/** Kept, not rebuilt, so that it stays open across reads. Lists `shown` IDs at most. */
function showDeleted(element: HTMLElement, ids: string[], shown: number): void {
  find(element, "[data-deleted]").hidden = ids.length === 0;
  find(element, "[data-deleted-label]").textContent = ids.length > shown ? `Deleted (the first ${shown})` : `Deleted (${ids.length})`;
  find(element, "[data-deleted-ids]").replaceChildren(...ids.slice(0, shown).map((id) => el("li", {}, [el("code", {}, [id])])));
}

function card({ id, values }: Doc): HTMLLIElement {
  const item = el("li", { className: "sde-doc" }, [
    el("div", { className: "sde-id" }, [
      el("span", { className: "sde-label" }, ["ID"]),
      el("code", {}, [id]),
      el("span", { className: "sde-actions" }, [action("edit", "st-btn st-btn-sm st-btn-ghost", ["Edit"]), action("delete", "st-btn st-btn-sm st-btn-ghost", ["Delete"])]),
    ]),
    fields(values),
  ]);
  item.dataset.id = id;
  return item;
}

/** Asks for confirmation in the card itself, because a deleted ID is gone for good. */
export function showDeleteConfirm(item: HTMLElement): void {
  find(item, ".sde-actions").replaceChildren(
    el("span", { className: "sde-warn" }, ["Delete for good? The ID can't be used again."]),
    action("cancel", "st-btn st-btn-sm", ["Cancel"]),
    action("confirm-delete", "st-btn st-btn-sm sde-danger", ["Delete record"]),
  );
}

/** The card's fields as a form, each with the device and write that last set it. */
export function showEditForm(item: HTMLElement, values: Untyped[string], stamps: { [field: string]: Stamp }): void {
  const rows = Object.entries(values).map(([name, value]) => {
    const stamp = stamps[name];
    const row = fieldRow(el("code", {}, [name]), textArea("value", valueText(value), `Value of ${name}`), stampLabel(stamp));
    row.dataset.name = name;
    return row;
  });
  const form = el("form", { className: "sde-edit" }, [
    ...rows,
    formError(),
    el("div", { className: "sde-edit-actions" }, [
      action("add-field", "st-btn st-btn-sm", ["Add field"]),
      el("span", { className: "sde-note" }, ["Fields can't be removed: set one to null instead."]),
      action("cancel", "st-btn st-btn-sm", ["Cancel"]),
      submit("Save changes"),
    ]),
  ]);
  form.dataset.form = "edit";
  find(item, ".sde-actions").replaceChildren();
  find(item, ".sde-fields").replaceWith(form);
  item.classList.add("sde-doc-editing");
}

export function addFieldRow(form: HTMLElement): void {
  const name = input("name", "", "New field name");
  name.placeholder = "field";
  const value = textArea("value", "", "New field value");
  value.placeholder = '"value"';
  const row = fieldRow(name, value, el("span", { className: "sde-stamp" }, ["new"]));
  find(form, ".sde-error").before(row);
  name.focus();
}

export function addRecordForm(list: HTMLElement, collection: string, id: string): void {
  list.querySelector("[data-form='add']")?.closest("li")?.remove();
  const values = textArea("values", "{\n  \n}", "Values");
  values.rows = 6;
  const form = el("form", { className: "sde-edit" }, [
    labelled("Collection", input("collection", collection, "Collection")),
    labelled("ID", input("id", id, "ID")),
    labelled("Values", values),
    formError(),
    el("div", { className: "sde-edit-actions" }, [action("cancel", "st-btn st-btn-sm", ["Cancel"]), submit("Insert record")]),
  ]);
  form.dataset.form = "add";
  list.prepend(el("li", { className: "sde-doc sde-doc-editing" }, [form]));
  values.focus();
  values.setSelectionRange(4, 4);
}

export function showFormError(form: HTMLElement, message: string): void {
  const error = find(form, ".sde-error");
  error.textContent = message;
  error.hidden = false;
}

/**
 * Each editable field as it is now typed, with the text the form gave it: a record's own fields
 * by their name, new ones by the name typed.
 */
export function typedFields(form: HTMLElement): FieldText[] {
  return [...form.querySelectorAll<HTMLElement>(".sde-field-row")].map((row) => {
    const value = find<HTMLTextAreaElement>(row, "[name=value]");
    const name = row.dataset.name;
    if (name === undefined) return { name: find<HTMLInputElement>(row, "[name=name]").value, text: value.value, filledWith: undefined };
    return { name, text: value.value, filledWith: value.defaultValue };
  });
}

function stampLabel(stamp: Stamp | undefined): HTMLElement {
  if (!stamp) return el("span", { className: "sde-stamp" }, [""]);
  // A counter, not a time: stamps hold no clock. A later counter wins a merge.
  return el("span", { className: "sde-stamp", title: `Last written by ${stamp.device}, at counter ${stamp.counter}` }, [`${stamp.device} #${stamp.counter}`]);
}

function fieldRow(name: HTMLElement, value: HTMLElement, stamp: HTMLElement): HTMLElement {
  return el("div", { className: "sde-field-row" }, [name, value, stamp]);
}

function labelled(text: string, control: HTMLElement): HTMLElement {
  return el("label", { className: "sde-labelled" }, [el("span", { className: "sde-label" }, [text]), control]);
}

function formError(): HTMLElement {
  const error = el("p", { className: "sde-error" }, []);
  error.hidden = true;
  error.setAttribute("role", "alert");
  return error;
}

function input(name: string, value: string, label: string): HTMLInputElement {
  const control = el("input", { className: "st-input" }, []);
  Object.assign(control, { name, value, spellcheck: false, autocomplete: "off" });
  control.setAttribute("aria-label", label);
  return control;
}

function textArea(name: string, value: string, label: string): HTMLTextAreaElement {
  const control = el("textarea", { className: "st-input sde-json" }, []);
  // Set as the default value, so the text the form was filled with can be told from what was typed.
  Object.assign(control, { name, defaultValue: value, spellcheck: false, rows: Math.min(8, value.split("\n").length) });
  control.setAttribute("aria-label", label);
  return control;
}

function submit(text: string): HTMLButtonElement {
  return el("button", { className: "st-btn st-btn-sm sde-primary" }, [text]);
}

function action(name: string, className: string, children: (Node | string)[]): HTMLButtonElement {
  const button = el("button", { className }, children);
  button.type = "button";
  button.dataset.action = name;
  return button;
}

/** An object's or array's entries, one per line, with nested ones folded. */
function fields(value: Json[] | { [key: string]: Json }): HTMLElement {
  return el(
    "dl",
    { className: "sde-fields" },
    Object.entries(value).map(([name, inner]) => el("div", {}, [el("dt", {}, [name]), el("dd", {}, [valueNode(inner)])])),
  );
}

function valueNode(value: Json): Node {
  // Empty ones too: there is nothing to unfold.
  if (value === null || typeof value !== "object" || Object.keys(value).length === 0) {
    return el("span", { className: `sde-${value === null ? "null" : typeof value}` }, [JSON.stringify(value)]);
  }
  return el("details", {}, [el("summary", {}, [foldLabel(value)]), fields(value)]);
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export function find<E extends Element = HTMLElement>(within: ParentNode, selector: string): E {
  const found = within.querySelector<E>(selector);
  if (!found) throw new Error(`the editor has no ${selector}`);
  return found;
}

/** An element with text and children, built without parsing HTML, so record data is never markup. */
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  properties: Partial<Pick<HTMLElement, "className" | "title">>,
  children: (Node | string)[],
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  Object.assign(element, properties);
  element.append(...children);
  return element;
}
