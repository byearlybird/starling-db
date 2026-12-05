// What the editor's forms mean: a record's fields as typed, turned into the writes to make; and
// what a merge did, put into words. Values are typed as JSON, so text goes in quotes; anything else
// would have to guess whether `12` is a number or text.
import type { Json } from "@starlingdb/core/wasm";

type Values = { [field: string]: Json };

/**
 * One field of the edit form, as typed. `filledWith` is the text the form showed for a field the
 * record already had, and `undefined` for a new one.
 */
export type FieldText = { name: string; text: string; filledWith: string | undefined };

export type ParsedEdit = { kind: "ok"; changed: Values } | { kind: "error"; message: string };

/**
 * The fields to update: only those whose value is not the one the form was filled with. The
 * fields left alone are not written, so a change made to them in this copy meanwhile is kept.
 * A copy merged later keeps one copy's record whole: this write, or the other copy's.
 */
export function parseEdit(fields: FieldText[]): ParsedEdit {
  const changed: Values = {};
  const seen = new Set<string>();
  for (const field of fields) {
    const name = field.name.trim();
    if (name === "") return { kind: "error", message: "A new field needs a name." };
    if (seen.has(name)) return { kind: "error", message: `There are two fields named ${name}.` };
    seen.add(name);
    const parsed = parseJson(name, field.text);
    if (parsed.kind === "error") return parsed;
    // Compared as values, so that retyping the spaces of a value is not a change to it.
    const unchanged = field.filledWith !== undefined && JSON.stringify(JSON.parse(field.filledWith)) === JSON.stringify(parsed.value);
    if (!unchanged) changed[name] = parsed.value;
  }
  return { kind: "ok", changed };
}

export type ParsedRecord = { kind: "ok"; collection: string; id: string; values: Values } | { kind: "error"; message: string };

export function parseRecord(collection: string, id: string, valuesText: string): ParsedRecord {
  if (collection.trim() === "") return { kind: "error", message: "The record needs a collection." };
  if (id.trim() === "") return { kind: "error", message: "The record needs an ID." };
  const parsed = parseJson("The record", valuesText);
  if (parsed.kind === "error") return parsed;
  const values = parsed.value;
  if (typeof values !== "object" || values === null || Array.isArray(values)) {
    return { kind: "error", message: 'The record must be an object, such as { "title": "Buy milk" }.' };
  }
  return { kind: "ok", collection: collection.trim(), id: id.trim(), values };
}

/** What merging the copy `name` did, for a person: how many records it changed, and whether the two now match. */
export function mergeReport(name: string, changed: { collection: string; id: string }[], same: boolean): string {
  const after = same ? "The two now hold the same records." : "This database also holds changes the copy lacks.";
  if (changed.length === 0) return `Merged ${name}: it held nothing new. ${after}`;
  const shown = changed.slice(0, 5).map(({ collection, id }) => `${collection}/${id}`);
  const more = changed.length > shown.length ? `, and ${changed.length - shown.length} more` : "";
  const records = changed.length === 1 ? "1 record" : `${changed.length} records`;
  return `Merged ${name}: ${records} changed here (${shown.join(", ")}${more}). ${after}`;
}

/** A value as it is shown for editing: one line for most, indented when it holds more. */
export function valueText(value: Json): string {
  const holdsMore = typeof value === "object" && value !== null && Object.keys(value).length > 0;
  return holdsMore ? JSON.stringify(value, null, 2) : JSON.stringify(value);
}

function parseJson(name: string, text: string): { kind: "ok"; value: Json } | { kind: "error"; message: string } {
  try {
    return { kind: "ok", value: JSON.parse(text) as Json };
  } catch {
    return { kind: "error", message: `${name} is not JSON. Text goes in quotes: "like this".` };
  }
}
