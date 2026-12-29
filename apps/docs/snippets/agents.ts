// The Parallel agents page shows the regions of this file. `bun lint` checks their types.
import { openMemory, sync } from "@byearlybird/starling-db";
import { open } from "@byearlybird/starling-db/node";
import type { Db } from "@byearlybird/starling-db";

type Contact = { name: string; phone: string; title: string | null };
type Note = { contact: string; text: string };
type Crm = { contacts: Contact; notes: Note };
declare function runAgent(name: string, copy: Db<Crm>): Promise<void>;
declare function looksRight(copy: Db<Crm>): Promise<boolean>;

// #region fork
const main = open<Crm>("/data/crm.starling", { device: "main" });
const bytes = main.toBytes();

const names = ["deduper", "enricher", "formatter", "importer"];
const copies = await Promise.all(names.map((name) => openMemory<Crm>({ device: name, bytes })));
// #endregion

// #region work
// The agents run at the same time. Each one reads and writes only its own copy.
await Promise.all(copies.map((copy, index) => runAgent(names[index], copy)));
// #endregion

// #region merge
for (const copy of copies) {
  await sync(main, (request) => copy.answerSync(request), {
    onChange: (changed) => console.log(`${changed.length} records changed`),
  });
}
// #endregion

const copy = copies[0];
// #region review
if (await looksRight(copy)) {
  await sync(main, (request) => copy.answerSync(request));
}
copy.close(); // A copy you do not merge changes nothing.
// #endregion

// #region notes
copy.insert("notes", crypto.randomUUID(), {
  contact: "a3f9c1",
  text: "title is from her signature",
});
// #endregion
