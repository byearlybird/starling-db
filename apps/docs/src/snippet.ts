import { readFileSync } from "node:fs";

// The pages take their code from compiled files. So a snippet cannot fall behind the API, and the
// build fails if a region is missing.

/** The code of `// #region <name>` in snippets/<file>.ts, from a reference such as "sync#answer". */
export function snippet(reference: string): string {
  const [file, name] = reference.split("#");
  const source = readFileSync(`${import.meta.dir}/../snippets/${file}.ts`, "utf8");
  const lines = source.split("\n");
  const start = lines.findIndex((line) => line.trim() === `// #region ${name}`);
  const end = lines.findIndex((line, index) => index > start && line.trim() === "// #endregion");
  if (start === -1 || end === -1) throw new Error(`there is no snippet "${reference}"`);
  const body = lines.slice(start + 1, end);
  const indents = body
    .filter((line) => line.trim() !== "")
    .map((line) => line.length - line.trimStart().length);
  const shared = Math.min(...indents);
  return body.map((line) => line.slice(shared)).join("\n");
}
