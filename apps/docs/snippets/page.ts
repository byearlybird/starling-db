// The TypeScript quickstart shows the regions of this file. `pnpm --filter docs check` checks their types.
// #region worker
const worker = new Worker(new URL("./db-worker.ts", import.meta.url), { type: "module" });
// #endregion

export { worker };
