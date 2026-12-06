// The Parallel agents page shows the regions of this file. `pnpm --filter docs check` checks their types.
import { open, openInMemory } from "@starlingdb/core";
import type { SharedDb } from "@starlingdb/core";

type Contact = { name: string; phone: string; title: string | null };
type Note = { contact: string; text: string };
type Crm = { contacts: Contact; notes: Note };
declare function runAgent(name: string, copy: SharedDb<Crm>): Promise<void>;
declare function looksRight(copy: SharedDb<Crm>): Promise<boolean>;

const main = await open<Crm>("crm.starling", "main");

// #region fork
const bytes = await main.toBytes();

const names = ["deduper", "enricher", "formatter", "importer"];
const copies = await Promise.all(names.map((name) => openInMemory<Crm>(name, bytes)));
// #endregion

// #region work
// The agents run at the same time. Each one reads and writes only its own copy.
await Promise.all(copies.map((copy, index) => runAgent(names[index], copy)));
// #endregion

// #region merge
for (const copy of copies) {
  const { changed } = await main.sync((request) => copy.answerSync(request));
  console.log(`${changed.length} records changed`);
}
// #endregion

const copy = copies[0];
// #region review
if (await looksRight(copy)) {
  await main.sync((request) => copy.answerSync(request));
}
await copy.close(); // A copy you do not merge changes nothing.
// #endregion

// #region notes
// Many agents can add notes about one contact, because each note is a record of its own.
await copy.insert("notes", crypto.randomUUID(), {
  contact: "a3f9c1",
  text: "title is from her signature",
});
// #endregion
