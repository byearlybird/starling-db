// starlingdb, in a web worker, without writing the worker. Write each kind of database as a class
// that extends `Database`, in a module both sides import; `serve` them in a one-line worker;
// `createClient` for them on the page. See the README.
export { Database } from "./database.js";
export type { DatabaseClass } from "./database.js";
export { createClient } from "./client.js";
export type { Client, Controls, Handle, Openers, OverallStatus } from "./client.js";
export type { OpenOptions, SyncOptions, SyncStatus } from "./protocol.js";
