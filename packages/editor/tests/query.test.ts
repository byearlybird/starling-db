import { expect, test } from "vite-plus/test";
import { foldLabel, pageLabel, parseQuery } from "../src/query";

test("an empty query bar asks for every record in ID order", () => {
  expect(parseQuery({ filter: "  ", sortField: "", direction: "asc" })).toEqual({
    kind: "ok",
    query: {},
  });
});

test("the filter is the API's where, and the sort its orderBy", () => {
  expect(
    parseQuery({
      filter: '[{ "done": false }, { "due": { "lt": "2026-12-01" } }]',
      sortField: " due ",
      direction: "desc",
    }),
  ).toEqual({
    kind: "ok",
    query: {
      where: [{ done: false }, { due: { lt: "2026-12-01" } }],
      orderBy: { field: "due", direction: "desc" },
    },
  });
});

test("a filter that is not JSON, or not an object, is refused with a reason", () => {
  const notJson = parseQuery({ filter: "{ done: false }", sortField: "", direction: "asc" });
  expect(notJson.kind === "error" && notJson.message.startsWith("The filter is not JSON")).toBe(
    true,
  );
  for (const filter of ["false", "null", '"done"']) {
    const parsed = parseQuery({ filter, sortField: "", direction: "asc" });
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
