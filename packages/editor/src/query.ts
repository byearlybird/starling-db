// The database checks a `where` in full and says what is wrong with it. So this file only turns
// the text into JSON, and catches the errors that the database could not explain as well.
import type { Json, Query, Untyped } from "@starlingdb/core/wasm";

export type ParsedQuery =
  | { kind: "ok"; query: Query<Untyped[string]> }
  | { kind: "error"; message: string };

/** Turns the filter box's text into a query. Empty text asks for every record, in ID order. */
export function parseQuery(text: string): ParsedQuery {
  const query: Query<Untyped[string]> = {};
  const filter = text.trim();
  if (filter !== "") {
    let where: unknown;
    try {
      where = JSON.parse(filter);
    } catch (error) {
      return {
        kind: "error",
        message: `The filter is not JSON: ${error instanceof Error ? error.message : String(error)}`,
      };
    }
    if (typeof where !== "object" || where === null || Array.isArray(where)) {
      return {
        kind: "error",
        message: 'The filter must be an object, such as { "done": false }.',
      };
    }
    query.where = where as Query<Untyped[string]>["where"];
  }
  return { kind: "ok", query };
}

export function pageLabel(offset: number, shown: number, total: number): string {
  if (shown === 0) return `0 of ${total}`;
  return `${offset + 1}–${offset + shown} of ${total}`;
}

export function foldLabel(value: Json[] | { [key: string]: Json }): string {
  if (Array.isArray(value)) return `Array (${value.length})`;
  const fields = Object.keys(value).length;
  return `Object (${fields} ${fields === 1 ? "field" : "fields"})`;
}
