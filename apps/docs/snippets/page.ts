// The page's side of the TypeScript quickstart, type-checked by `bun run --filter docs check`.
// #region worker
// In your page's code. The database code goes in db-worker.ts.
const worker = new Worker(new URL("./db-worker.ts", import.meta.url), { type: "module" });
// #endregion

export { worker };
