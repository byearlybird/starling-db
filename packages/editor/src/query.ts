// The editor's pure parts: what the query bar's text means, and how a page of results is labelled.
// The database checks a `where` in full and says what is wrong with it, so this only turns the
// text into JSON and catches what the database could not explain as well.
import type { Json, Query, Untyped } from "@starlingdb/core/wasm";

export type Direction = "asc" | "desc";

/** What the query bar holds, as typed. */
export type QueryText = { filter: string; sortField: string; direction: Direction };

export type ParsedQuery = { kind: "ok"; query: Query<Untyped[string]> } | { kind: "error"; message: string };

export function parseQuery(text: QueryText): ParsedQuery {
  const query: Query<Untyped[string]> = {};
  const filter = text.filter.trim();
  if (filter !== "") {
    let where: unknown;
    try {
      where = JSON.parse(filter);
    } catch (error) {
      return { kind: "error", message: `The filter is not JSON: ${error instanceof Error ? error.message : String(error)}` };
    }
    if (typeof where !== "object" || where === null) {
      return { kind: "error", message: 'The filter must be an object, such as { "done": false }, or an array of them.' };
    }
    query.where = where as Query<Untyped[string]>["where"];
  }
  const sortField = text.sortField.trim();
  if (sortField !== "") query.orderBy = { field: sortField, direction: text.direction };
  return { kind: "ok", query };
}

/** "1–20 of 418", counting from one, as a person would. */
export function pageLabel(offset: number, shown: number, total: number): string {
  if (shown === 0) return `0 of ${total}`;
  return `${offset + 1}–${offset + shown} of ${total}`;
}

/** What a folded object or array says about itself. */
export function foldLabel(value: Json[] | { [key: string]: Json }): string {
  if (Array.isArray(value)) return `Array (${value.length})`;
  const fields = Object.keys(value).length;
  return `Object (${fields} ${fields === 1 ? "field" : "fields"})`;
}
