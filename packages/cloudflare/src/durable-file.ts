// A database's file, kept in the SQLite storage of a Cloudflare Durable Object: `Db` reads and
// writes it as it does an OPFS file, through the same six methods.
//
//   this.db = new Db<Schema>(durableFile(ctx.storage), "server");   // in the object's constructor
//
// The file is cut into pages of one size, a row each, so a commit writes the pages it touched and
// a read fetches the ones it needs. A page no row holds reads as zeros.
//
// Durable Objects commit what one request wrote together, before its response leaves, so `flush`
// has nothing to do. The object must be SQLite-backed (`new_sqlite_classes` in its migration):
// only those have the synchronous `sql` this reads and writes through.
import type { SyncFile } from "@starlingdb/core";

/** What this needs of a Durable Object's `ctx.storage.sql`. */
export type SqlStorage = {
  exec(query: string, ...bindings: unknown[]): { toArray(): Record<string, unknown>[] };
};

/**
 * How many bytes a row holds in a file made now. A file keeps the size it was made with, which is
 * stored beside it, so this can change without any file having to be rewritten.
 */
const PAGE_BYTES = 16 * 1024;

/** The database's file in a Durable Object's storage, created empty if it is not there. */
export function durableFile(storage: { sql: SqlStorage }): SyncFile {
  const { sql } = storage;
  sql.exec("CREATE TABLE IF NOT EXISTS starling_pages (page INTEGER PRIMARY KEY, bytes BLOB NOT NULL)");
  sql.exec(
    "CREATE TABLE IF NOT EXISTS starling_file (id INTEGER PRIMARY KEY CHECK (id = 0), size_bytes INTEGER NOT NULL, page_bytes INTEGER NOT NULL)",
  );
  sql.exec("INSERT OR IGNORE INTO starling_file (id, size_bytes, page_bytes) VALUES (0, 0, ?)", PAGE_BYTES);
  const [stored] = sql.exec("SELECT size_bytes, page_bytes FROM starling_file WHERE id = 0").toArray();
  const pageBytes = Number(stored.page_bytes);
  // Only this object writes the file, so its size is read once.
  let sizeBytes = Number(stored.size_bytes);

  function setSize(bytes: number) {
    if (bytes === sizeBytes) return;
    sql.exec("UPDATE starling_file SET size_bytes = ? WHERE id = 0", bytes);
    sizeBytes = bytes;
  }

  /** The stored pages from `first` to `last`, by number. */
  function load(first: number, last: number): Map<number, Uint8Array> {
    const rows = sql.exec("SELECT page, bytes FROM starling_pages WHERE page BETWEEN ? AND ?", first, last).toArray();
    return new Map(rows.map((row) => [Number(row.page), new Uint8Array(row.bytes as ArrayBuffer)]));
  }

  function store(page: number, bytes: Uint8Array) {
    sql.exec("INSERT OR REPLACE INTO starling_pages (page, bytes) VALUES (?, ?)", page, bytes);
  }

  return {
    read(buffer, { at }) {
      const count = Math.max(0, Math.min(buffer.length, sizeBytes - at));
      if (count === 0) return 0;
      const first = Math.floor(at / pageBytes);
      const last = Math.floor((at + count - 1) / pageBytes);
      const stored = load(first, last);
      for (let page = first; page <= last; page++) {
        // The part of this page that was asked for, as offsets within the file.
        const from = Math.max(at, page * pageBytes);
        const to = Math.min(at + count, (page + 1) * pageBytes);
        const bytes = stored.get(page);
        const target = buffer.subarray(from - at, to - at);
        if (bytes) target.set(bytes.subarray(from - page * pageBytes, to - page * pageBytes));
        else target.fill(0);
      }
      return count;
    },

    write(bytes, { at }) {
      if (bytes.length === 0) return 0; // writing nothing past the end does not lengthen a file
      const end = at + bytes.length;
      for (let page = Math.floor(at / pageBytes); page * pageBytes < end; page++) {
        const start = page * pageBytes;
        const from = Math.max(at, start);
        const to = Math.min(end, start + pageBytes);
        const part = bytes.subarray(from - at, to - at);
        if (part.length === pageBytes) {
          store(page, part.slice()); // a copy: `bytes` is the caller's memory, which the row must not share
          continue;
        }
        // Written in part, so the rest stays as it was: zeros, if the page is past the end or has no row.
        const held = start < sizeBytes ? load(page, page).get(page) : undefined;
        const next = held ?? new Uint8Array(pageBytes);
        next.set(part, from - start);
        store(page, next);
      }
      if (end > sizeBytes) setSize(end);
      return bytes.length;
    },

    truncate(lengthBytes) {
      if (lengthBytes < sizeBytes) {
        const last = Math.ceil(lengthBytes / pageBytes) - 1;
        sql.exec("DELETE FROM starling_pages WHERE page > ?", last);
        // What the last page held past the new end must read as zeros if the file grows again.
        const kept = lengthBytes - last * pageBytes;
        const page = kept < pageBytes ? load(last, last).get(last) : undefined;
        if (page) {
          page.fill(0, kept);
          store(last, page);
        }
      }
      setSize(lengthBytes);
    },

    getSize: () => sizeBytes,
    flush() {},
    close() {},
  };
}
