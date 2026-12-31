---
title: Read and write records
description: Write, filter, sort and count records with StarlingDB in TypeScript.
---

This guide shows how to write, find and count the records in a database. You need an open
database; if you don't have one yet, start with the [quickstart](/typescript/quickstart/).

## Describe your records

A schema is a TypeScript type that lists each collection and the type of its records. TypeScript
checks your code against it.

```ts snippet="records#schema"

```

Records hold JSON only. Store a date as a string, such as `date.toISOString()`, not as a `Date`.

> [!CAUTION]
> The database doesn't check stored records against the schema. If your schema changes, records from
> an older version of your app can lack a field or hold a different type.

## Use the database

Calls on `db` return their results directly, so you don't need `await`:

```ts snippet="records#use"

```

## Choose an ID

You choose each record's ID:

- **Use a random ID for an ordinary record,** such as a to-do. Then two copies never create the
  same ID.
- **Use a fixed ID for a record that every copy shares,** such as your app's settings. If two
  copies each create it, they merge into one record.

```ts snippet="records#ids"

```

## Write records

`insert` creates a record, `update` changes only the fields you give, and `delete` removes the
record.

```ts snippet="records#writes"

```

To clear a field, set it to `null`. You can't remove a field.

> [!CAUTION]
> You can't reuse the ID of a deleted record, on this copy or any other.

## Handle an error

Every error that StarlingDB throws is a `DbError`, a type from `@byearlybird/starling-db`, with a `code`.
Check the code, not the message. For example,
`insert` fails with `"exists"` if a record already has the ID:

```ts snippet="records#errors"

```

## Group writes into one transaction

To save several changes together, use `transaction`. Either all of its changes are saved, or none
are.

```ts snippet="records#transaction"

```

Inside the function, use `tx` in place of `db`. The function must not be `async`.

To load many records at once, write them in one transaction:

```ts snippet="records#bulk"

```

## Filter records

Pass a `where` to `query` to choose which records you get. A record must meet every condition in
it. Besides plain values, you can test ranges, lists, text and arrays:

```ts snippet="records#where"

```

To match records that meet any one of several conditions, list them under `any`:

```ts snippet="records#nested"

```

To test the fields of an object, nest a `where` in its condition. To find an object in an array, give
`contains` conditions in place of a value. One object must meet them all:

```ts snippet="records#inside"

```

You can nest these as deep as your data goes.

## Sort and page results

Use `orderBy` to sort by a field, and `offset` and `limit` to get one page. `count` gives the total
number of matches.

```ts snippet="records#order"

```

You can sort by top-level fields only, not by fields inside an object. Records that lack the sort field
are left out of a sorted query.

## Performance and design

StarlingDB aims to stay simple, so it has no indexes. For app data, it doesn't need them. A query
scans the whole collection. `get` reads one record directly, so it stays fast at any size.

Query time grows with the collection. If a collection could grow to a million records, split it, for
example with one database for each project.

StarlingDB is document-oriented: each record is simply a JSON object. There are no joins, and no
foreign-key constraints. Two copies could each make a valid change that breaks such a rule once
they merge.

## Next steps

- [Merging](/merging/) explains what happens when two copies change the same record.
