import type { Collections, Tx } from "@starlingdb/core";

/** Names a database handle has already, so no method may take them. */
export const RESERVED = ["status", "onChange", "onStatus", "sync", "close", "destroy"];

/**
 * A kind of database: extend it with the schema as its type argument, and write what the page may
 * do as methods, which the README's "Methods" describes. Each call makes a new instance, so a
 * class with a constructor of its own passes the transaction on: `constructor(tx) { super(tx); }`.
 */
export abstract class Database<Schema extends Collections<Schema>> {
  constructor(protected readonly tx: Tx<Schema>) {}
}

export type DatabaseClass = abstract new (tx: Tx<any>) => Database<any>;

/** The names of a database class's methods, its own and those it inherits from its own bases. */
export function methodNames(database: DatabaseClass): string[] {
  const names = new Set<string>();
  for (
    let proto = database.prototype;
    proto && proto !== Database.prototype;
    proto = Object.getPrototypeOf(proto)
  ) {
    for (const name of Object.getOwnPropertyNames(proto)) {
      if (
        name !== "constructor" &&
        typeof Object.getOwnPropertyDescriptor(proto, name)?.value === "function"
      )
        names.add(name);
    }
  }
  const taken = [...names].find((name) => RESERVED.includes(name));
  if (taken)
    throw new Error(
      `"${taken}" is a database handle's own: name ${database.name}'s method something else`,
    );
  return [...names];
}
