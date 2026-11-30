// An editor for a starlingdb database: its collections and bookmarks, and the records of one
// collection as documents, found with the same `where` and `orderBy` as the API, and edited in place.
//
//   import { mount } from "starlingdb-editor";
//   import "starlingdb-editor/editor.css";   // needs Starling Mono's tokens and stylesheet
//   mount(document.querySelector("#editor"), await open("app.starling", "editor"), "app.starling");
//
// It reads and writes through the `SharedDb` it is given, so on the app's own origin it works on
// the app's OPFS file, taking turns with the app's tabs, and its writes are stamped with the device
// name that file was opened as. It shows what was there when it last read, and reads only what an
// action changes: a page turn reads that page, and Refresh reads everything again.
// Open file reads a file from disk into a database in memory: changes to it are kept only by
// downloading the file again. Merge a copy merges every record of another file into the database
// being looked at, as syncing with that copy would, and leaves the copy's file as it was.
import { openInMemory, type SharedDb } from "starlingdb";
import type { Query, Untyped } from "starlingdb/wasm";
import { mergeReport, parseEdit, parseRecord } from "./edit.js";
import { type Direction, parseQuery } from "./query.js";
import {
  addFieldRow,
  addRecordForm,
  el,
  find,
  type Page,
  type Sidebar,
  shell,
  showDeleteConfirm,
  showEditForm,
  showFormError,
  showPage,
  showSidebar,
  typedFields,
} from "./render.js";

const PAGE_SIZE = 20;
/** One more than that are read, to tell whether there are more. */
const DELETED_SHOWN = 100;
/** The device a file opened from disk writes as. */
const FILE_DEVICE = "editor";

/** What Verify last found, for the database being looked at. */
type Check = { kind: "unchecked" } | { kind: "checking" } | { kind: "verified" } | { kind: "damaged"; message: string };

/**
 * The database being looked at: the one `mount` was given, or one opened from a file, which the
 * editor closes, and whose changes are lost unless it is downloaded.
 */
type Source = { kind: "given"; db: SharedDb; name: string } | { kind: "file"; db: SharedDb; name: string; unsaved: boolean };

/**
 * What is being looked at. The query is the one last run, not what the bar holds while typing: a
 * new search is a new object, so the same object is the same search.
 */
type View = { collection: string | undefined; query: Query<Untyped[string]>; offset: number };

/** What was last read, and the view it was read for. */
type Shown = { view: View; sidebar: Sidebar; page: Page };

/** Shows `db`, called `name` in the top bar, in `element`, replacing what it held. */
export function mount(element: HTMLElement, db: SharedDb, name: string): void {
  element.replaceChildren(shell());
  const queryForm = find<HTMLFormElement>(element, "[data-query]");
  const error = find<HTMLElement>(element, "[data-error]");
  let source: Source = { kind: "given", db, name };
  let view: View = { collection: undefined, query: {}, offset: 0 };
  let shown: Shown | undefined;
  // A read that finished after a later one began is out of date, and is dropped.
  let reads = 0;
  // Counts the changes that make the last Verify result out of date: a write, a merge, another file.
  let changes = 0;

  /** Shows `next`, reading only what the last read does not hold for it. */
  async function show(next: View): Promise<void> {
    view = next;
    const read = ++reads;
    const held = shown;
    const { db } = source;
    find(element, "[data-source]").textContent = source.name;
    find(element, "[data-unsaved]").hidden = !(source.kind === "file" && source.unsaved);
    find(element, "[data-notice]").hidden = true;
    try {
      const sidebar = held?.sidebar ?? (await readSidebar(db));
      const collection = next.collection ?? sidebar.collections[0]?.name;
      const page = collection === undefined ? { docs: [], total: 0, deletedIds: [] } : await readPage(db, collection, next, held);
      if (read !== reads) return;
      view = { ...next, collection };
      shown = { view, sidebar, page };
      showSidebar(find(element, "[data-sidebar]"), sidebar, collection);
      showPage(element, collection, page, view.offset, DELETED_SHOWN);
      error.hidden = true;
    } catch (failure) {
      if (read !== reads) return;
      showError(messageOf(failure));
    }
  }

  function showError(message: string): void {
    error.textContent = message;
    error.hidden = false;
  }

  function showCheck(check: Check): void {
    const status = find(element, "[data-check]");
    status.className = check.kind === "damaged" ? "st-sync st-sync-error" : check.kind === "verified" ? "st-sync" : "st-sync st-sync-offline";
    find(status, "[data-check-text]").textContent = {
      unchecked: "Not verified",
      checking: "Verifying",
      verified: "Verified",
      damaged: "Damaged",
    }[check.kind];
    status.title = check.kind === "damaged" ? check.message : "";
    if (check.kind === "damaged") showError(`The file is damaged: ${check.message}`);
  }

  /** The database changed, or is another: what was read and what Verify found no longer hold. */
  function outdate(): void {
    shown = undefined;
    changes++;
    showCheck({ kind: "unchecked" });
  }

  async function verify(): Promise<void> {
    const verifying = ++changes;
    const { db } = source;
    showCheck({ kind: "checking" });
    let check: Check;
    try {
      await db.verify();
      check = { kind: "verified" };
    } catch (failure) {
      check = { kind: "damaged", message: messageOf(failure) };
    }
    if (verifying === changes) showCheck(check);
  }

  async function openFile(file: File): Promise<void> {
    if (source.kind === "file" && source.unsaved && !confirm(`Your changes to ${source.name} have not been downloaded. Open ${file.name} anyway?`)) {
      return;
    }
    let opened: SharedDb;
    try {
      opened = await openInMemory(FILE_DEVICE, new Uint8Array(await file.arrayBuffer()));
    } catch (failure) {
      return showError(`${file.name} could not be opened: ${messageOf(failure)}`);
    }
    const previous = source;
    source = { kind: "file", db: opened, name: file.name, unsaved: false };
    outdate();
    queryForm.reset();
    await show({ collection: undefined, query: {}, offset: 0 });
    if (previous.kind === "file") await previous.db.close();
  }

  async function mergeCopy(file: File): Promise<void> {
    let copy: SharedDb;
    try {
      copy = await openInMemory(FILE_DEVICE, new Uint8Array(await file.arrayBuffer()));
    } catch (failure) {
      return showError(`${file.name} could not be opened: ${messageOf(failure)}`);
    }
    try {
      // A bookmark the copy never set gives every record it holds.
      const bookmarks = new Set(await copy.bookmarks());
      let unset = "starlingdb-editor";
      while (bookmarks.has(unset)) unset += "-";
      const changed = await source.db.merge(await copy.changesSinceBookmark(unset));
      const same = (await source.db.root()) === (await copy.root());
      if (changed.length > 0) {
        if (source.kind === "file") source = { ...source, unsaved: true };
        outdate();
      }
      await show(view);
      const notice = find(element, "[data-notice]");
      notice.textContent = mergeReport(file.name, changed, same);
      notice.hidden = false;
    } catch (failure) {
      showError(`${file.name} could not be merged: ${messageOf(failure)}`);
    } finally {
      await copy.close();
    }
  }

  async function download(): Promise<void> {
    const saved = source;
    let bytes: Uint8Array<ArrayBuffer>;
    try {
      bytes = await saved.db.toBytes();
    } catch (failure) {
      return showError(`The file could not be read for downloading: ${messageOf(failure)}`);
    }
    const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
    const link = el("a", {}, []);
    link.href = url;
    link.download = saved.name;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url));
    if (source === saved && source.kind === "file") {
      source = { ...source, unsaved: false };
      find(element, "[data-unsaved]").hidden = true;
    }
  }

  /** Makes a write from a form. True once made; if refused, false, and the form says why. */
  async function write(form: HTMLElement, run: (db: SharedDb) => Promise<void>): Promise<boolean> {
    try {
      await run(source.db);
    } catch (failure) {
      showFormError(form, messageOf(failure));
      return false;
    }
    if (source.kind === "file") source = { ...source, unsaved: true };
    outdate();
    return true;
  }

  async function edit(item: HTMLElement, id: string): Promise<void> {
    const collection = view.collection;
    if (collection === undefined) return;
    try {
      // Read again, as the card shows what was there when the page was read.
      const state = await source.db.state(collection, id);
      if (state.kind !== "live") return showError(`${id} has been deleted since this page was read. Refresh to see it gone.`);
      showEditForm(item, state.values, (await source.db.stamps(collection, id)) ?? {});
    } catch (failure) {
      showError(messageOf(failure));
    }
  }

  async function save(form: HTMLFormElement): Promise<void> {
    const id = form.closest<HTMLElement>("[data-id]")?.dataset.id;
    const collection = view.collection;
    if (id === undefined || collection === undefined) return;
    const parsed = parseEdit(typedFields(form));
    if (parsed.kind === "error") return showFormError(form, parsed.message);
    if (Object.keys(parsed.changed).length === 0) return show(view);
    if (await write(form, (db) => db.update(collection, id, parsed.changed))) await show(view);
  }

  async function insert(form: HTMLFormElement): Promise<void> {
    const fields = new FormData(form);
    const parsed = parseRecord(String(fields.get("collection")), String(fields.get("id")), String(fields.get("values")));
    if (parsed.kind === "error") return showFormError(form, parsed.message);
    if (!(await write(form, (db) => db.insert(parsed.collection, parsed.id, parsed.values)))) return;
    if (parsed.collection === view.collection) return show(view);
    queryForm.reset();
    await show({ collection: parsed.collection, query: {}, offset: 0 });
  }

  async function remove(item: HTMLElement, id: string): Promise<void> {
    const collection = view.collection;
    if (collection === undefined) return;
    if (await write(item, (db) => db.delete(collection, id))) await show(view);
  }

  queryForm.addEventListener("submit", (event) => {
    event.preventDefault();
    const fields = new FormData(queryForm);
    const direction: Direction = fields.get("direction") === "desc" ? "desc" : "asc";
    const parsed = parseQuery({ filter: String(fields.get("filter")), sortField: String(fields.get("sortField")), direction });
    if (parsed.kind === "error") return showError(parsed.message);
    void show({ ...view, query: parsed.query, offset: 0 });
  });

  // The card forms, which come and go with the records.
  element.addEventListener("submit", (event) => {
    const form = event.target as HTMLFormElement;
    if (form === queryForm) return;
    event.preventDefault();
    if (form.dataset.form === "edit") void save(form);
    if (form.dataset.form === "add") void insert(form);
  });

  for (const [selector, run] of [
    ["[data-open]", openFile],
    ["[data-merge]", mergeCopy],
  ] as const) {
    find<HTMLInputElement>(element, selector).addEventListener("change", (event) => {
      const input = event.target as HTMLInputElement;
      const file = input.files?.[0];
      // So that choosing the same file again is a change too.
      input.value = "";
      if (file) void run(file);
    });
  }

  element.addEventListener("click", (event) => {
    const button = (event.target as Element).closest<HTMLElement>("[data-action]");
    if (!button) return;
    const item = button.closest<HTMLElement>("[data-id]");
    const id = item?.dataset.id;
    switch (button.dataset.action) {
      case "verify":
        return void verify();
      case "download":
        return void download();
      case "collection":
        queryForm.reset();
        return void show({ collection: button.dataset.collection, query: {}, offset: 0 });
      case "reset":
        queryForm.reset();
        return void show({ ...view, query: {}, offset: 0 });
      case "page":
        return void show({ ...view, offset: Math.max(0, view.offset + Number(button.dataset.step) * PAGE_SIZE) });
      case "refresh":
        // Another tab may have written to the file since. One opened from disk is this page's alone.
        if (source.kind === "given") outdate();
        shown = undefined;
        return void show(view);
      case "add-record":
        return addRecordForm(find(element, "[data-docs]"), view.collection ?? "", crypto.randomUUID());
      case "add-field": {
        const form = button.closest("form");
        if (form) addFieldRow(form);
        return;
      }
      case "cancel":
        return void show(view);
      case "edit":
        if (item && id) void edit(item, id);
        return;
      case "delete":
        if (item) showDeleteConfirm(item);
        return;
      case "confirm-delete":
        if (item && id) void remove(item, id);
        return;
    }
  });

  // Changes to a file opened from disk live only in this page until it is downloaded.
  addEventListener("beforeunload", (event) => {
    if (element.isConnected && source.kind === "file" && source.unsaved) event.preventDefault();
  });

  showCheck({ kind: "unchecked" });
  void show(view);
}

async function readSidebar(db: SharedDb): Promise<Sidebar> {
  const collections = [];
  for (const name of await db.collections()) collections.push({ name, count: await db.count(name) });
  const bookmarks = [];
  for (const name of await db.bookmarks()) {
    bookmarks.push({ name, unsent: (await db.changesSinceBookmark(name)).length });
  }
  return { collections, bookmarks, sizeBytes: await db.sizeBytes(), root: await db.root() };
}

/** The page `view` asks for. What `held` already has for the same collection, search or page is kept, not read. */
async function readPage(db: SharedDb, collection: string, view: View, held: Shown | undefined): Promise<Page> {
  const sameCollection = held?.view.collection === collection ? held : undefined;
  const sameSearch = sameCollection?.view.query === view.query ? sameCollection : undefined;
  const samePage = sameSearch?.view.offset === view.offset ? sameSearch : undefined;
  return {
    docs: samePage?.page.docs ?? (await db.query(collection, { ...view.query, offset: view.offset, limit: PAGE_SIZE })),
    // The same query as for the records, as `orderBy` leaves out records without the field.
    total: sameSearch?.page.total ?? (await db.count(collection, view.query)),
    deletedIds: sameCollection?.page.deletedIds ?? (await db.deletedIds(collection, DELETED_SHOWN + 1)),
  };
}

function messageOf(failure: unknown): string {
  return failure instanceof Error ? failure.message : String(failure);
}
