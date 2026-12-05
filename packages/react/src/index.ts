// @starlingdb/worker in React: hooks for a client's databases, what they hold and how they sync.
// `createHooks` makes them for one client, which says how each database is opened, so a
// component only names the database it wants. There is no provider: the hooks hold the client.
import { useEffect, useState, useSyncExternalStore } from "react";
import type { Client, DatabaseClass, Handle, Openers, OverallStatus, SyncStatus } from "@starlingdb/worker";

/** Anything that says when it changed: a database's handle, or the client for every database. */
export type Changing = { onChange(listener: () => void): () => void };

/** Closes waiting a moment, so that React's development double mount doesn't close what it opens again. */
const later = (close: () => unknown) => setTimeout(close, 0);

/**
 * The hooks for `client`, made once, beside it:
 *
 *   export const client = createClient(databases, { worker, open: { tasks: …, project: (id: string) => … } });
 *   export const { useDatabase, useDatabases, useQuery, useSyncStatus } = createHooks(client);
 *
 * A component names a database as the client does, by its opener's argument:
 * `useDatabase("tasks")`, `useDatabase("project", id)`.
 */
export function createHooks<Databases extends Record<string, DatabaseClass>, Open extends Openers<Databases>>(client: Client<Databases, Open>) {
  /**
   * Opens a database while the component is mounted, and closes it after: `arg` is its opener's,
   * if it takes one. Components that open the same file share one handle. `undefined` until it's
   * open.
   */
  function useDatabase<K extends keyof Databases & string>(database: K, ...arg: Parameters<Open[K]>): Handle<Databases[K]> | undefined {
    return useOpened(database, [arg])[0];
  }

  /**
   * `useDatabase` for a list: one database for each item, such as one per project, in the same
   * order. An item is the opener's argument. Each is `undefined` until it's open; one that stays
   * in the list when it changes stays open, and keeps its handle. One that leaves the list is closed.
   */
  function useDatabases<K extends keyof Databases & string>(database: K, items: Parameters<Open[K]>[0][]): (Handle<Databases[K]> | undefined)[] {
    return useOpened(
      database,
      items.map((item) => [item]),
    );
  }

  function useOpened<K extends keyof Databases & string>(database: K, args: unknown[][]): (Handle<Databases[K]> | undefined)[] {
    type Arg = Parameters<Open[K]>;
    // Only the file is compared between renders: a database stays open while its opener gives the same one.
    const files = args.map((arg) => client.file(database, ...(arg as Arg)));
    const key = files.join("\n");
    const [opened, setOpened] = useState<{ database: string; dbs: Map<string, Handle<Databases[K]>> }>();
    useEffect(() => {
      // Each is opened again before the last list's are closed, so one in both stays open.
      const dbs = new Map(args.map((arg, i) => [files[i], client.open(database, ...(arg as Arg))]));
      setOpened({ database, dbs });
      return () => void later(() => dbs.forEach((db) => db.close()));
    }, [database, key]);
    const current = opened?.database === database ? opened.dbs : undefined;
    return files.map((file) => current?.get(file));
  }

  /**
   * The status to show: of every database together, the worst of theirs; or, given a database,
   * its own, `undefined` until it's open or if it doesn't sync.
   */
  function useSyncStatus(): OverallStatus;
  function useSyncStatus(db: Handle<DatabaseClass> | undefined): SyncStatus | undefined;
  function useSyncStatus(db?: Handle<DatabaseClass>): SyncStatus | undefined {
    const source: { status: SyncStatus | undefined; onStatus(listener: () => void): () => void } | undefined = arguments.length === 0 ? client : db;
    return useSyncExternalStore(
      (listener) => {
        const stop = source?.onStatus(listener);
        return () => void stop?.();
      },
      () => source?.status,
    );
  }

  return { useDatabase, useDatabases, useQuery, useSyncStatus };
}

/**
 * Runs `load` now, and again after each change `source` tells of: a database, or the client for
 * a change to any. `undefined` until the first load resolves, or while `source` is. A load that
 * resolves after a newer one started is dropped. One that rejects is thrown from the component,
 * for the nearest error boundary: a failed query never looks like one still loading.
 *
 * `load` is given `source`, so a database that may not be open yet needs no check:
 *
 *   const db = useDatabase("tasks");
 *   const tasks = useQuery(db, (db) => db.tasks());
 */
export function useQuery<S extends Changing, T>(source: S | null | undefined, load: (source: S) => Promise<T>, deps: unknown[] = []): T | undefined {
  const [value, setValue] = useState<T>();
  const [failed, setFailed] = useState<{ error: unknown }>();
  if (failed) throw failed.error;
  useEffect(() => {
    if (!source) {
      setValue(undefined);
      return;
    }
    let latest = 0;
    let mounted = true;
    const run = () => {
      const run = ++latest;
      load(source).then(
        (loaded) => mounted && run === latest && setValue(() => loaded),
        (error) => mounted && run === latest && setFailed({ error }),
      );
    };
    run();
    const stop = source.onChange(run);
    return () => {
      mounted = false;
      stop();
    };
  }, [source, ...deps]);
  return source ? value : undefined;
}
