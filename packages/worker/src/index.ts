// starlingdb, in a web worker, without writing the worker. Write each kind of database as a class
// that extends `Database`, in a module both sides import; `serve` them in a one-line worker;
// `createClient` for them on the page. See the README.
export { Database } from "./database";
export type { DatabaseClass } from "./database";
export { createClient } from "./client";
export type { Client, Controls, Handle, Openers, OverallStatus } from "./client";
export type { OpenOptions, SyncOptions, SyncStatus } from "./protocol";
