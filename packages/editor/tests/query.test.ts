import { expect, test } from "vite-plus/test";
import { foldLabel, pageLabel, parseQuery } from "../src/query";

test("an empty filter asks for every record in ID order", () => {
  expect(parseQuery("  ")).toEqual({ kind: "ok", query: {} });
});

test("the filter is the API's where", () => {
  expect(parseQuery('{ "any": [{ "done": false }, { "due": { "lt": "2026-12-01" } }] }')).toEqual({
    kind: "ok",
    query: { where: { any: [{ done: false }, { due: { lt: "2026-12-01" } }] } },
  });
});

test("a filter that is not JSON, or not an object, is refused with a reason", () => {
  const notJson = parseQuery("{ done: false }");
  expect(notJson.kind === "error" && notJson.message.startsWith("The filter is not JSON")).toBe(
    true,
  );
  for (const filter of ["false", "null", '"done"', '[{ "done": false }]']) {
    const parsed = parseQuery(filter);
    expect(
      parsed.kind === "error" && parsed.message.startsWith("The filter must be an object"),
    ).toBe(true);
  }
});

test("pages are labelled from one", () => {
  expect(pageLabel(0, 20, 418)).toBe("1–20 of 418");
  expect(pageLabel(400, 18, 418)).toBe("401–418 of 418");
  expect(pageLabel(0, 0, 0)).toBe("0 of 0");
});

test("folded values say how much they hold", () => {
  expect(foldLabel(["a", "b"])).toBe("Array (2)");
  expect(foldLabel({ city: "Oslo" })).toBe("Object (1 field)");
  expect(foldLabel({})).toBe("Object (0 fields)");
});
