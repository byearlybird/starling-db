// The homepage's agents demo. Both the page and the worker read this script. The page shows what
// each agent says, and the worker makes each write.
//
// Two agents change the same contact on purpose: the formatter fixes its name and the enricher sets
// its title. Both changes are kept.

export type Contact = { name: string; title: string | null };
export type Crm = { contacts: Contact };

export type Write =
  | { kind: "update"; id: string; values: Partial<Contact> }
  | { kind: "delete"; id: string };

export type Agent = {
  device: string;
  key: string;
  label: string;
  summary: string;
  writes: Write[];
};

// IDs are fixed so that the script can name them.
export const SEED: { id: string; values: Contact }[] = [
  { id: "a3f9c1", values: { name: "ada lindqvist", title: null } },
  { id: "7be210", values: { name: "Ada Lindqvist", title: null } },
  { id: "c41d07", values: { name: "BEN OKAFOR", title: null } },
  { id: "e92b6a", values: { name: "Cara Mendes", title: null } },
];

export const AGENTS: Agent[] = [
  {
    device: "formatter",
    key: "F",
    label: "Formatter",
    summary: "Fixed 2 names.",
    writes: [
      { kind: "update", id: "a3f9c1", values: { name: "Ada Lindqvist" } },
      { kind: "update", id: "c41d07", values: { name: "Ben Okafor" } },
    ],
  },
  {
    device: "enricher",
    key: "E",
    label: "Enricher",
    summary: "Added 2 job titles.",
    writes: [
      { kind: "update", id: "a3f9c1", values: { title: "Head of Data" } },
      { kind: "update", id: "e92b6a", values: { title: "Founder" } },
    ],
  },
  {
    device: "deduper",
    key: "D",
    label: "Deduper",
    summary: "Deleted 1 duplicate.",
    writes: [{ kind: "delete", id: "7be210" }],
  },
];
