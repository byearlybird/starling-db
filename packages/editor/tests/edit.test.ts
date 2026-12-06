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

test("an edit with bad JSON is refused with a reason", () => {
  const fields = filled();
  fields[0].text = "Buy oat milk";
  expect(parseEdit(fields)).toEqual({
    kind: "error",
    message: 'title is not JSON. Text goes in quotes: "like this".',
  });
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

test("a merge says how many records it changed", () => {
  expect(mergeReport("phone.starling", 7)).toBe("Merged phone.starling: 7 records changed here.");
  expect(mergeReport("phone.starling", 1)).toBe("Merged phone.starling: 1 record changed here.");
  expect(mergeReport("phone.starling", 0)).toBe("Merged phone.starling: it held nothing new.");
});
