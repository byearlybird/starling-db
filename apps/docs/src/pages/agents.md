---
title: Run agents in parallel
description: Give each agent its own copy of the database so they all write at once, then merge the copies back.
---

This guide lets several agents write to one database at the same time. Each agent gets its own
copy, and you merge the copies back when they finish. Without copies, agents sharing one file must
take turns.

Merges give the same result in any order, and a failed agent costs nothing: just don't merge its
copy.

## 1. Give each agent a copy

Open the main database and get it as bytes, then open one copy for each agent from those bytes. Pass
each agent's name as `device`, and the stamps from `stamps` start with the name of the agent that
wrote each field.

```ts snippet="agents#fork"

```

## 2. Let the agents work

Run the agents. They don't need to know about each other.

```ts snippet="agents#work"

```

## 3. Check a copy before you merge it

You can't undo a merge. A copy is a database, so if you don't trust an agent's work, query its copy
first, and merge it only if it looks right.

```ts snippet="agents#review"

```

## 4. Merge the copies back

Sync the main database with each copy. A sync sends only the records that differ.

```ts snippet="agents#merge"

```

## Avoid lost edits

Records merge field by field. If two agents change different fields of the same record, both
changes are kept. If they change the same field, only one change is kept, and the merge doesn't ask
you which. To avoid losing work:

- **Give each agent its own fields or records to write.** For example, one agent sets titles and
  another fixes names.
- **Use random IDs for new records,** so two agents never insert the same ID. For example, many
  agents can add notes about one contact, because each note is its own record:

```ts snippet="agents#notes"

```

- **Remember that a deletion always wins,** even over another agent's change to the same record.

## Next steps

- [Merging](/merging/) explains which change wins.
