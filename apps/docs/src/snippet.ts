/**
 * The lines of `source` between `// #region <name>` and the next `// #endregion`, without the
 * indent they share. The pages show their code this way, out of files that are compiled, so a
 * snippet cannot fall behind the API; a region that is gone fails the build.
 */
export function region(source: string, name: string): string {
  const lines = source.split("\n");
  const start = lines.findIndex((line) => line.trim() === `// #region ${name}`);
  const end = lines.findIndex((line, index) => index > start && line.trim() === "// #endregion");
  if (start === -1 || end === -1) throw new Error(`there is no region "${name}"`);
  const body = lines.slice(start + 1, end);
  const indents = body.filter((line) => line.trim() !== "").map((line) => line.length - line.trimStart().length);
  const shared = Math.min(...indents);
  return body.map((line) => line.slice(shared)).join("\n");
}
