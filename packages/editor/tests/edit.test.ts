import { expect, test } from "vite-plus/test";
import { mergeReport, parseEdit, parseRecord, valueText } from "../src/edit";

const original = { title: "Buy milk", done: false, place: { city: "Oslo", floor: 2 } };

const filled = () =>
  Object.entries(original).map(([name, value]) => ({
    name,
    text: valueText(value),
    filledWith: valueText(value),
  }));

test("an edit updates only the fields whose value was changed in the form", () => {
  const fields = filled();
  expect(parseEdit(fields)).toEqual({ kind: "ok", changed: {} });
  fields[1].text = "true";
  fields[2].text = '{ "city": "Oslo", "floor": 3 }';
  expect(parseEdit(fields)).toEqual({
    kind: "ok",
    changed: { done: true, place: { city: "Oslo", floor: 3 } },
  });
});

test("retyping a value's spaces is not a change to it", () => {
  const fields = filled();
  fields[2].text = '{"city":"Oslo",   "floor":2}';
  expect(parseEdit(fields)).toEqual({ kind: "ok", changed: {} });
});

test("a new field is added, with its name trimmed", () => {
  expect(parseEdit([{ name: " due ", text: '"2026-12-01"', filledWith: undefined }])).toEqual({
    kind: "ok",
    changed: { due: "2026-12-01" },
  });
});

test("an edit with bad JSON, no name or a repeated name is refused with a reason", () => {
  const refused = (fields: { name: string; text: string }[]) => {
    const parsed = parseEdit(fields.map((field) => ({ ...field, filledWith: undefined })));
    return parsed.kind === "error" ? parsed.message : "accepted";
  };
  expect(refused([{ name: "title", text: "Buy oat milk" }])).toBe(
    'title is not JSON. Text goes in quotes: "like this".',
  );
  expect(refused([{ name: " ", text: "1" }])).toBe("A new field needs a name.");
  expect(refused([...filled(), { name: "done", text: "false" }])).toBe(
    "There are two fields named done.",
  );
});

test("a new record needs a collection, an ID and an object", () => {
  expect(parseRecord(" todos ", " t1 ", '{ "title": "Buy milk" }')).toEqual({
    kind: "ok",
    collection: "todos",
    id: "t1",
    values: { title: "Buy milk" },
  });
  for (const [collection, id, values] of [
    ["", "t1", "{}"],
    ["todos", "", "{}"],
    ["todos", "t1", "[]"],
    ["todos", "t1", "{"],
  ]) {
    expect(parseRecord(collection, id, values).kind).toBe("error");
  }
});

test("values that hold more are indented for editing", () => {
  expect(valueText("Buy milk")).toBe('"Buy milk"');
  expect(valueText([])).toBe("[]");
  expect(valueText(["a"])).toBe('[\n  "a"\n]');
});

test("a merge says what it changed, five records at most, and whether the copies now match", () => {
  const changed = ["t1", "t2", "t3", "t4", "t5", "t6", "t7"].map((id) => ({
    collection: "todos",
    id,
  }));
  expect(mergeReport("phone.starling", changed, false)).toBe(
    "Merged phone.starling: 7 records changed here (todos/t1, todos/t2, todos/t3, todos/t4, todos/t5, and 2 more). This database also holds changes the copy lacks.",
  );
  expect(mergeReport("phone.starling", changed.slice(0, 1), true)).toBe(
    "Merged phone.starling: 1 record changed here (todos/t1). The two now hold the same records.",
  );
  expect(mergeReport("phone.starling", [], true)).toBe(
    "Merged phone.starling: it held nothing new. The two now hold the same records.",
  );
});
