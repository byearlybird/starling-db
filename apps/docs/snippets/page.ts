// The TypeScript quickstart shows the regions. Type-checked by `pnpm --filter docs check`.
// #region worker
const worker = new Worker(new URL("./db-worker.ts", import.meta.url), { type: "module" });
// #endregion

export { worker };
