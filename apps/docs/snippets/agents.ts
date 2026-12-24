// The Parallel agents page shows the regions of this file. `bun run --filter docs check` checks their types.
import { memory, open, sync } from "@starlingdb/core";
import type { SharedDb } from "@starlingdb/core";

type Contact = { name: string; phone: string; title: string | null };
type Note = { contact: string; text: string };
type Crm = { contacts: Contact; notes: Note };
declare function runAgent(name: string, copy: SharedDb<Crm>): Promise<void>;
declare function looksRight(copy: SharedDb<Crm>): Promise<boolean>;

const main = await open<Crm>("crm.starling", { device: "main" });

// #region fork
const bytes = await main.use((db) => db.toBytes());

const names = ["deduper", "enricher", "formatter", "importer"];
const copies = await Promise.all(
  names.map((name) => open<Crm>(name, { device: name, adapter: memory({ [name]: bytes }) })),
);
// #endregion

// #region work
// The agents run at the same time. Each one reads and writes only its own copy.
await Promise.all(copies.map((copy, index) => runAgent(names[index], copy)));
// #endregion

// #region merge
for (const copy of copies) {
  await sync(main, (request) => copy.use((db) => db.answerSync(request)), {
    onChange: (changed) => console.log(`${changed.length} records changed`),
  });
}
// #endregion

const copy = copies[0];
// #region review
if (await looksRight(copy)) {
  await sync(main, (request) => copy.use((db) => db.answerSync(request)));
}
await copy.close(); // A copy you do not merge changes nothing.
// #endregion

// #region notes
await copy.use((db) =>
  db.insert("notes", crypto.randomUUID(), {
    contact: "a3f9c1",
    text: "title is from her signature",
  }),
);
// #endregion
