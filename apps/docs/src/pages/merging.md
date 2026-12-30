---
title: Merging
description: How copies of a StarlingDB database merge, which change wins, and how to keep copies in sync.
---

Every device keeps its own copy of a database and works on it with or without a connection. When
two copies merge, they end up with the same records. You can merge in any order, as often as you
like, and the result is the same.

A merge between two copies is called a sync.

## Which change wins

StarlingDB applies three rules, in this order:

1. **A deletion always wins.** If any copy deletes a record, it is deleted everywhere after the
   merge, even if another copy changed it.
2. **Different fields don't conflict.** If one copy changes a record's title and another changes
   its due date, the merged record has both changes.
3. **For the same field, the copy that has written that record more often wins.** On a tie, the
   device name that sorts later wins.

> [!CAUTION]
> The winner isn't always the copy that wrote most recently. And because fields merge separately, a
> merged record can hold a mix that no single copy wrote. Put values that must agree in one field.

## Design your records for merging

- **Put values that change together in one field.** An object or array in a field merges as one
  value.
- **Put values that change separately in separate fields,** so copies can change them without a
  conflict.
- **Use `null` to clear a field.** You can't remove one.
- **Don't rely on rules between records.** For example, a record can refer to one that another
  copy deleted.
- **Use random IDs for ordinary records.** Two copies that insert the same ID get one merged record.

## Device names

Each write is stamped with the name of the copy that made it. That's a random name, new each time you
open the database, so no two copies share one.

To see which copy wrote a field, pass a `device` when you open the database, and read it back with
`stamps`. It comes before the random part, as in `laptop-3f9a12bc04de`.

## Sync with another copy

One copy asks and the other answers. Requests and answers are plain JSON, so send them any way you
like.

1. **On the copy that asks, call `sync`.** Give it your database and a function that sends a
   request to the other copy and returns the answer. `onChange` hears which records changed, so you can show them again.

```ts snippet="sync#sync"

```

2. **On the copy that answers, pass each request to `answerSync`** and send back what it returns.

```ts snippet="sync#answer"

```

Usually each device asks and a server answers, but two devices can also sync directly.

### What a sync sends

A sync sends only the fields that changed, so it stays small even for a large database. Neither
copy remembers the other, so a sync that fails partway does no harm: just sync again.

## Check that two copies match

Compare the copies' roots. A root is a short code that sums up every record in a copy, so two
copies with the same records have the same root.

## Limits

- **StarlingDB doesn't send data.** Your app carries each request and answer between devices.
- **Deleted records are never fully removed.** The ID of a deleted record stays in the file.
- **Tabs don't share a database.** One tab at a time can have it open. The client of
  [Starling](https://github.com/byearlybird/starling) shares one between tabs.
