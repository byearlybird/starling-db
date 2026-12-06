// Both the page and the worker read this script. The page shows each step, and the worker makes
// each write.
//
// The script has two collisions on purpose. The enricher and the formatter both update one
// contact, and the deduper deletes a contact the formatter also updates.

export type Contact = { name: string; phone: string; title: string | null };
export type Note = { contact: string; text: string };
export type Crm = { contacts: Contact; notes: Note };

/** One thing an agent does. `at` is the number of steps after the run starts. */
export type Step = { at: number } & (
  | { kind: "say"; text: string }
  | { kind: "insert"; collection: "contacts"; id: string; values: Contact }
  | { kind: "insert"; collection: "notes"; id: string; values: Note }
  | { kind: "update"; collection: "contacts"; id: string; values: Partial<Contact> }
  | { kind: "delete"; collection: "contacts"; id: string; why: string }
) & {
    /**
     * Shown under a write when another agent's write collides with it, from step `from` on.
     * `dropped` marks the write that the merge leaves out.
     */
    flag?: { text: string; from: number; dropped: boolean };
  };

export type Agent = { device: string; label: string; task: string; steps: Step[] };

// IDs are fixed so that the script can name them.
export const SEED: { id: string; values: Contact }[] = [
  { id: "a3f9c1", values: { name: "ada lindqvist", phone: "0113 496 0102", title: null } },
  { id: "7be210", values: { name: "Ada Lindqvist", phone: "+44 113 496 0102", title: null } },
  { id: "c41d07", values: { name: "BEN OKAFOR", phone: "0113 4960155", title: null } },
  { id: "e92b6a", values: { name: "Cara Mendes", phone: "+44 113 496 0171", title: null } },
  { id: "19f0d3", values: { name: "Dev Patel", phone: "+44 113 496 0188", title: null } },
  { id: "5a7c2e", values: { name: "dev patel", phone: "+44 113 496 0188", title: null } },
  { id: "d06e44", values: { name: "Elif Sahin", phone: "01134960123", title: null } },
  { id: "8b31f9", values: { name: "Finn Aalto", phone: "+44 113 496 0140", title: null } },
];

export const AGENTS: Agent[] = [
  {
    device: "agent-1",
    label: "Deduper",
    task: "remove duplicates",
    steps: [
      { at: 1, kind: "say", text: "Looking for contacts that share a phone number." },
      { at: 3, kind: "delete", collection: "contacts", id: "7be210", why: "same number as a3f9c1" },
      {
        at: 4,
        kind: "insert",
        collection: "notes",
        id: "k3f9a1",
        values: { contact: "a3f9c1", text: "removed duplicate 7be210" },
      },
      {
        at: 6,
        kind: "delete",
        collection: "contacts",
        id: "5a7c2e",
        why: "same number as 19f0d3",
        flag: { text: "Also written by the formatter", from: 8, dropped: false },
      },
      {
        at: 7,
        kind: "insert",
        collection: "notes",
        id: "m2b8e5",
        values: { contact: "19f0d3", text: "removed duplicate 5a7c2e" },
      },
      { at: 9, kind: "say", text: "Two duplicates removed." },
    ],
  },
  {
    device: "agent-2",
    label: "Enricher",
    task: "add job titles",
    steps: [
      { at: 2, kind: "say", text: "Finding job titles in email signatures." },
      {
        at: 4,
        kind: "update",
        collection: "contacts",
        id: "a3f9c1",
        values: { title: "Head of Data" },
        flag: { text: "Also written by the formatter", from: 4, dropped: false },
      },
      { at: 6, kind: "update", collection: "contacts", id: "e92b6a", values: { title: "Founder" } },
      {
        at: 8,
        kind: "insert",
        collection: "notes",
        id: "p7c2d8",
        values: { contact: "a3f9c1", text: "title is from her signature" },
      },
      { at: 10, kind: "update", collection: "contacts", id: "19f0d3", values: { title: "Buyer" } },
      { at: 12, kind: "say", text: "Three titles added." },
    ],
  },
  {
    device: "agent-3",
    label: "Formatter",
    task: "fix names and phones",
    steps: [
      {
        at: 1,
        kind: "say",
        text: "Fixing capitals in names, and writing every phone number one way.",
      },
      {
        at: 2,
        kind: "update",
        collection: "contacts",
        id: "a3f9c1",
        values: { name: "Ada Lindqvist" },
        flag: { text: "Also written by the enricher", from: 4, dropped: false },
      },
      {
        at: 4,
        kind: "update",
        collection: "contacts",
        id: "a3f9c1",
        values: { phone: "+44 113 496 0102" },
        flag: { text: "Also written by the enricher", from: 4, dropped: false },
      },
      {
        at: 6,
        kind: "update",
        collection: "contacts",
        id: "c41d07",
        values: { name: "Ben Okafor", phone: "+44 113 496 0155" },
      },
      {
        at: 8,
        kind: "update",
        collection: "contacts",
        id: "5a7c2e",
        values: { name: "Dev Patel" },
        flag: { text: "Deleted by the deduper", from: 8, dropped: true },
      },
      {
        at: 10,
        kind: "update",
        collection: "contacts",
        id: "d06e44",
        values: { phone: "+44 113 496 0123" },
      },
      { at: 12, kind: "say", text: "Done." },
    ],
  },
  {
    device: "agent-4",
    label: "Importer",
    task: "add the sign-up sheet",
    steps: [
      {
        at: 1,
        kind: "say",
        text: "Reading the sign-up sheet. Three people are not in the database yet.",
      },
      {
        at: 3,
        kind: "insert",
        collection: "contacts",
        id: "f2a8b5",
        values: { name: "Gia Romano", phone: "+44 113 496 0116", title: null },
      },
      {
        at: 5,
        kind: "insert",
        collection: "contacts",
        id: "0c9e71",
        values: { name: "Hugo Brandt", phone: "+44 113 496 0162", title: null },
      },
      {
        at: 7,
        kind: "insert",
        collection: "contacts",
        id: "b6d4a0",
        values: { name: "Ines Duarte", phone: "+44 113 496 0109", title: null },
      },
      { at: 8, kind: "say", text: "Three contacts added." },
    ],
  },
];

export const LAST_STEP = Math.max(...AGENTS.flatMap((agent) => agent.steps.map((step) => step.at)));

export const UPDATED_TWICE = "a3f9c1";
export const DELETED_AND_UPDATED = "5a7c2e";
