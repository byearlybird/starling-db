import { useEffect, useState, useSyncExternalStore } from "react";
import type {
  Client,
  DatabaseClass,
  Handle,
  Openers,
  OverallStatus,
  SyncStatus,
} from "@starlingdb/worker";

/** Anything that reports when it changed: a database's handle, or the client for every database. */
export type Changing = { onChange(listener: () => void): () => void };

/** Delays a close for a moment, so that React's double mount in development doesn't close what it opens again. */
const later = (close: () => unknown) => setTimeout(close, 0);

/**
 * Makes the hooks for `client`. Call it once, next to where the client is made.
 * A component names a database as the client does, by its opener's argument:
 * `useDatabase("project", id)`.
 */
export function createHooks<
  Databases extends Record<string, DatabaseClass>,
  Open extends Openers<Databases>,
>(client: Client<Databases, Open>) {
  /**
   * Opens a database while the component is mounted, and closes it after.
   * `arg` is the opener's argument, if the opener takes one.
   * Components that open the same file share one handle.
   * Returns `undefined` until the database is open.
   */
  function useDatabase<K extends keyof Databases & string>(
    database: K,
    ...arg: Parameters<Open[K]>
  ): Handle<Databases[K]> | undefined {
    return useOpened(database, [arg])[0];
  }

  /**
   * `useDatabase` for a list. Returns one database for each item, such as one per project, in the
   * same order. Each item is the opener's argument.
   * Each database is `undefined` until it's open.
   * When the list changes, a database that stays in the list stays open and keeps its handle.
   * A database that leaves the list is closed.
   */
  function useDatabases<K extends keyof Databases & string>(
    database: K,
    items: Parameters<Open[K]>[0][],
  ): (Handle<Databases[K]> | undefined)[] {
    return useOpened(
      database,
      items.map((item) => [item]),
    );
  }

  function useOpened<K extends keyof Databases & string>(
    database: K,
    args: unknown[][],
  ): (Handle<Databases[K]> | undefined)[] {
    type Arg = Parameters<Open[K]>;
    const files = args.map((arg) => client.file(database, ...(arg as Arg)));
    const key = files.join("\n");
    const [opened, setOpened] = useState<{
      database: string;
      dbs: Map<string, Handle<Databases[K]>>;
    }>();
    useEffect(() => {
      // Open the new list before closing the old one, so a database in both lists stays open.
      const dbs = new Map(args.map((arg, i) => [files[i], client.open(database, ...(arg as Arg))]));
      setOpened({ database, dbs });
      return () => void later(() => dbs.forEach((db) => db.close()));
    }, [database, key]);
    const current = opened?.database === database ? opened.dbs : undefined;
    return files.map((file) => current?.get(file));
  }

  /**
   * The sync status to show.
   * With no argument, it is the worst status of all databases together.
   * Given a database, it is that database's own status. That is `undefined` until the database is
   * open, or if it doesn't sync.
   */
  function useSyncStatus(): OverallStatus;
  function useSyncStatus(db: Handle<DatabaseClass> | undefined): SyncStatus | undefined;
  function useSyncStatus(db?: Handle<DatabaseClass>): SyncStatus | undefined {
    const source:
      | { status: SyncStatus | undefined; onStatus(listener: () => void): () => void }
      | undefined = arguments.length === 0 ? client : db;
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
 * Runs `load` now, and again after each change that `source` reports.
 * `source` is a database, or the client to hear of a change to any database.
 * Returns `undefined` until the first load resolves, and while `source` is `undefined`.
 * A load that resolves after a newer one started is dropped.
 * A load that rejects is thrown from the component, for the nearest error boundary. So a failed
 * query never looks like one still loading.
 * `load` is given `source`, so a database that may not be open yet needs no check.
 */
export function useQuery<S extends Changing, T>(
  source: S | null | undefined,
  load: (source: S) => Promise<T>,
  deps: unknown[] = [],
): T | undefined {
  const [value, setValue] = useState<T>();
  const [failed, setFailed] = useState<{ error: unknown }>();
  if (failed) throw failed.error;
  // `load` is not a dependency, because it is usually a new closure each render. Put what it reads in `deps`.
  useEffect(() => {
    if (!source) {
      setValue(undefined);
      return;
    }
    let latest = 0;
    let mounted = true;
    const run = () => {
      const attempt = ++latest;
      load(source).then(
        // Wrapped, so that a `T` that is itself a function is stored and not called as an updater.
        (loaded) => mounted && attempt === latest && setValue(() => loaded),
        (error) => mounted && attempt === latest && setFailed({ error }),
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
