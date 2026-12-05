// What a database is: a class whose type argument is its schema and whose methods are what the
// page can do with it. Both sides import it: the worker runs the methods, and the page learns
// their names and types from the class.
import type { Collections, Tx } from "@starlingdb/core";

/** Names a database handle has already, so no method may take them. */
export const RESERVED = ["status", "onChange", "onStatus", "sync", "close", "destroy"];

/**
 * A kind of database. Extend it with the schema as its type argument, and write what the page
 * may do as methods:
 *
 *   export class Tasks extends Database<{ tasks: Task }> {
 *     add(title: string) {
 *       this.tx.insert("tasks", crypto.randomUUID(), { title, done: false });
 *     }
 *     all() {
 *       return this.tx.query("tasks");
 *     }
 *   }
 *
 * Each call makes a new instance, given the call's transaction, so a field of the class keeps
 * nothing from one call to the next. A class that has a constructor of its own passes the
 * transaction on: `constructor(tx) { super(tx); }`.
 *
 * Each method runs in one transaction, in the worker. What it writes commits together, or not at
 * all if it throws, and no other tab's write comes between its reads and its writes. A method
 * that wrote anything is followed by a sync, and the other tabs hear of it.
 *
 * Methods must be methods (`add() {}`, not `add = () => {}`), and not async: a transaction is
 * synchronous. They run in the worker, so they can't use the page's variables, and what they take
 * and return crosses between the two, so it must be data that `postMessage` can copy.
 */
export abstract class Database<Schema extends Collections<Schema>> {
  /** `tx` is the transaction of the method being run: the worker makes an instance for each call. */
  constructor(protected readonly tx: Tx<Schema>) {}
}

/** A class that extends `Database`. */
export type DatabaseClass = abstract new (tx: Tx<any>) => Database<any>;

/** The names of a database class's methods, its own and those it inherits from its own bases. */
export function methodNames(database: DatabaseClass): string[] {
  const names = new Set<string>();
  for (let proto = database.prototype; proto && proto !== Database.prototype; proto = Object.getPrototypeOf(proto)) {
    for (const name of Object.getOwnPropertyNames(proto)) {
      if (name !== "constructor" && typeof Object.getOwnPropertyDescriptor(proto, name)?.value === "function") names.add(name);
    }
  }
  const taken = [...names].find((name) => RESERVED.includes(name));
  if (taken) throw new Error(`"${taken}" is a database handle's own: name ${database.name}'s method something else`);
  return [...names];
}
