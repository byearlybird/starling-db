// The TypeScript code of the Parallel agents page, type-checked by `bun run --filter docs check`.
import { open, openInMemory } from "@starlingdb/core";
import type { SharedDb } from "@starlingdb/core";

type Contact = { name: string; phone: string; title: string | null };
type Note = { contact: string; text: string };
type Crm = { contacts: Contact; notes: Note };
declare function runAgent(name: string, copy: SharedDb<Crm>): Promise<void>;
declare function looksRight(copy: SharedDb<Crm>): Promise<boolean>;

const main = await open<Crm>("crm.starling", "main");

// #region fork
// The whole database, as bytes. Every agent starts from the same records.
const bytes = await main.toBytes();

// One copy for each agent, each with a device name of its own.
const names = ["deduper", "enricher", "formatter", "importer"];
const copies = await Promise.all(names.map((name) => openInMemory<Crm>(name, bytes)));
// #endregion

// #region work
// The agents run at the same time. Each one reads and writes only its own copy.
await Promise.all(copies.map((copy, index) => runAgent(names[index], copy)));
// #endregion

// #region merge
// Sync the main database with each copy. The order does not matter.
for (const copy of copies) {
  const { changed } = await main.sync((request) => copy.answerSync(request));
  console.log(`${changed.length} records changed`);
}
// #endregion

const copy = copies[0];
// #region review
// A copy is a database like any other. Read it before you merge it.
if (await looksRight(copy)) {
  await main.sync((request) => copy.answerSync(request));
}
await copy.close(); // A copy you do not merge changes nothing.
// #endregion

// #region notes
// Many agents can add notes about one contact, because each note is a record of its own.
await copy.insert("notes", crypto.randomUUID(), { contact: "a3f9c1", text: "title is from her signature" });
// #endregion
