// Values are typed as JSON, so text goes in quotes. Any other format would have to guess whether
// `12` is a number or text.
import type { Json } from "@starlingdb/core/wasm";

type Values = { [field: string]: Json };

/** One field of the edit form, as typed. `filledWith` is the text the form first showed for it. */
export type FieldText = { name: string; text: string; filledWith: string };

export type ParsedEdit = { kind: "ok"; changed: Values } | { kind: "error"; message: string };

/**
 * Works out the fields to update: only those whose value differs from the one the form was filled
 * with.
 * Fields left alone are not written, so they keep their stamps. A change made to them in the
 * meantime, here or in a copy merged later, is therefore kept.
 */
export function parseEdit(fields: FieldText[]): ParsedEdit {
  const changed: Values = {};
  for (const field of fields) {
    const parsed = parseJson(field.name, field.text);
    if (parsed.kind === "error") return parsed;
    // Compare as values, so that retyping the spaces in a value does not count as a change.
    const unchanged = JSON.stringify(JSON.parse(field.filledWith)) === JSON.stringify(parsed.value);
    if (!unchanged) changed[field.name] = parsed.value;
  }
  return { kind: "ok", changed };
}

export type ParsedRecord =
  | { kind: "ok"; collection: string; id: string; values: Values }
  | { kind: "error"; message: string };

export function parseRecord(collection: string, id: string, valuesText: string): ParsedRecord {
  if (collection.trim() === "") return { kind: "error", message: "The record needs a collection." };
  if (id.trim() === "") return { kind: "error", message: "The record needs an ID." };
  const parsed = parseJson("The record", valuesText);
  if (parsed.kind === "error") return parsed;
  const values = parsed.value;
  if (typeof values !== "object" || values === null || Array.isArray(values)) {
    return {
      kind: "error",
      message: 'The record must be an object, such as { "title": "Buy milk" }.',
    };
  }
  return { kind: "ok", collection: collection.trim(), id: id.trim(), values };
}

/** Says how many records merging the copy `name` changed here. */
export function mergeReport(name: string, changed: number): string {
  if (changed === 0) return `Merged ${name}: it held nothing new.`;
  return `Merged ${name}: ${changed === 1 ? "1 record" : `${changed} records`} changed here.`;
}

export function valueText(value: Json): string {
  const holdsMore = typeof value === "object" && value !== null && Object.keys(value).length > 0;
  return holdsMore ? JSON.stringify(value, null, 2) : JSON.stringify(value);
}

function parseJson(
  name: string,
  text: string,
): { kind: "ok"; value: Json } | { kind: "error"; message: string } {
  try {
    return { kind: "ok", value: JSON.parse(text) as Json };
  } catch {
    return { kind: "error", message: `${name} is not JSON. Text goes in quotes: "like this".` };
  }
}
