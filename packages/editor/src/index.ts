// The editor reads and writes through the `SharedDb` it is given. So on the app's own origin it
// works on the app's OPFS file and takes turns with the app's tabs. Its writes are stamped with
// the device name that the file was opened with.
// It shows what was there when it last read. Every action reads again, and so does Refresh.
// "Merge a copy" syncs with the copy in memory, and leaves the copy's file unchanged.
import { type HeldDb, memory, open, type SharedDb } from "@starlingdb/core";
import type { Query, Untyped } from "@starlingdb/core/wasm";
import { mergeReport, parseEdit, parseRecord } from "./edit";
import { parseQuery } from "./query";
import {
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
} from "./render";

const PAGE_SIZE = 20;
/** How many deleted IDs are listed. One more is read, to tell whether there are more. */
const DELETED_SHOWN = 100;
const FILE_DEVICE = "editor";

/**
 * The database being looked at. It is either the one `mount` was given, or one opened from a file.
 * The editor closes a database opened from a file, and its changes are lost unless it is
 * downloaded.
 */
type Source =
  | { kind: "given"; db: SharedDb; name: string }
  | { kind: "file"; db: SharedDb; name: string; unsaved: boolean };

/** What is being looked at. The query is the one last run, not what the filter box holds while typing. */
type View = { collection: string | undefined; query: Query<Untyped[string]>; offset: number };

/** Shows `db` in `element`, replacing what `element` held. The top bar calls the database `name`. */
export function mount(element: HTMLElement, db: SharedDb, name: string): void {
  element.replaceChildren(shell());
  const queryForm = find<HTMLFormElement>(element, "[data-query]");
  const error = find<HTMLElement>(element, "[data-error]");
  const notice = find<HTMLElement>(element, "[data-notice]");
  let source: Source = { kind: "given", db, name };
  let view: View = { collection: undefined, query: {}, offset: 0 };
  // A read that finishes after a later read began is out of date, and is dropped.
  let reads = 0;

  /** Reads `next` and shows it. */
  async function show(next: View): Promise<void> {
    view = next;
    const read = ++reads;
    find(element, "[data-source]").textContent = source.name;
    find(element, "[data-unsaved]").hidden = !(source.kind === "file" && source.unsaved);
    notice.hidden = true;
    try {
      const { sidebar, collection, page } = await source.db.use((db) => {
        const sidebar = readSidebar(db);
        const collection = next.collection ?? sidebar.collections[0]?.name;
        const page =
          collection === undefined
            ? { docs: [], total: 0, deletedIds: [] }
            : readPage(db, collection, next);
        return { sidebar, collection, page };
      });
      if (read !== reads) return;
      view = { ...next, collection };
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

  /** Shows a message that the next read clears. */
  function showNotice(message: string): void {
    notice.textContent = message;
    notice.hidden = false;
  }

  async function verify(): Promise<void> {
    const { db, name } = source;
    showNotice(`Verifying ${name}.`);
    let damage: string | undefined;
    try {
      await db.use((db) => db.verify());
    } catch (failure) {
      damage = messageOf(failure);
    }
    // Say nothing about a file that is no longer the one being looked at.
    if (source.db !== db) return;
    if (damage !== undefined) {
      notice.hidden = true;
      return showError(`${name} is damaged: ${damage}`);
    }
    error.hidden = true;
    showNotice(`${name} is verified. Nothing in it is damaged.`);
  }

  /** Opens a copy of `file` in memory. */
  async function openCopy(file: File): Promise<SharedDb> {
    const bytes = new Uint8Array(await file.arrayBuffer());
    return open(file.name, { device: FILE_DEVICE, adapter: memory({ [file.name]: bytes }) });
  }

  async function openFile(file: File): Promise<void> {
    if (
      source.kind === "file" &&
      source.unsaved &&
      !confirm(`Your changes to ${source.name} have not been downloaded. Open ${file.name} anyway?`)
    ) {
      return;
    }
    let opened: SharedDb;
    try {
      opened = await openCopy(file);
    } catch (failure) {
      return showError(`${file.name} could not be opened: ${messageOf(failure)}`);
    }
    const previous = source;
    source = { kind: "file", db: opened, name: file.name, unsaved: false };
    queryForm.reset();
    await show({ collection: undefined, query: {}, offset: 0 });
    if (previous.kind === "file") await previous.db.close();
  }

  async function mergeCopy(file: File): Promise<void> {
    let copy: SharedDb;
    try {
      copy = await openCopy(file);
    } catch (failure) {
      return showError(`${file.name} could not be opened: ${messageOf(failure)}`);
    }
    try {
      // Sync with the copy in memory, which is dropped afterwards. What this database sends it is
      // lost.
      let count = 0;
      await source.db.sync((request) => copy.use((db) => db.answerSync(request)), {
        onChange: (changed) => {
          count += changed.length;
          if (source.kind === "file") source = { ...source, unsaved: true };
        },
      });
      await show(view);
      showNotice(mergeReport(file.name, count));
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
      bytes = await saved.db.use((db) => db.toBytes());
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

  /** Makes a write from a form. Returns true once made. If refused, returns false, and the form says why. */
  async function write(form: HTMLElement, run: (db: HeldDb) => void): Promise<boolean> {
    try {
      await source.db.use(run);
    } catch (failure) {
      showFormError(form, messageOf(failure));
      return false;
    }
    if (source.kind === "file") source = { ...source, unsaved: true };
    return true;
  }

  async function edit(item: HTMLElement, id: string): Promise<void> {
    const collection = view.collection;
    if (collection === undefined) return;
    try {
      // Read again, because the card shows what was there when the page was read.
      const state = await source.db.use((db) => db.state(collection, id));
      if (state.kind !== "live")
        return showError(
          `${id} has been deleted since this page was read. Refresh to see it gone.`,
        );
      showEditForm(item, state.values);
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
    const parsed = parseRecord(
      // The form asks for a collection only when the database has none.
      view.collection ?? String(fields.get("collection")),
      String(fields.get("id")),
      String(fields.get("values")),
    );
    if (parsed.kind === "error") return showFormError(form, parsed.message);
    if (!(await write(form, (db) => db.insert(parsed.collection, parsed.id, parsed.values))))
      return;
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
    const parsed = parseQuery(String(new FormData(queryForm).get("filter")));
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
      // Clear the input, so that choosing the same file again also counts as a change.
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
      case "page":
        return void show({
          ...view,
          offset: Math.max(0, view.offset + Number(button.dataset.step) * PAGE_SIZE),
        });
      case "refresh":
        // Another tab may have written to the file since.
        return void show(view);
      case "add-record":
        return addRecordForm(find(element, "[data-docs]"), view.collection, crypto.randomUUID());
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

  void show(view);
}

function readSidebar(db: HeldDb): Sidebar {
  const collections = db.collections().map((name) => ({ name, count: db.count(name) }));
  return { collections, sizeBytes: db.sizeBytes() };
}

function readPage(db: HeldDb, collection: string, view: View): Page {
  return {
    docs: db.query(collection, { ...view.query, offset: view.offset, limit: PAGE_SIZE }),
    // Count with the same filter as the records.
    total: db.count(collection, view.query),
    deletedIds: db.deletedIds(collection, DELETED_SHOWN + 1),
  };
}

function messageOf(failure: unknown): string {
  return failure instanceof Error ? failure.message : String(failure);
}
