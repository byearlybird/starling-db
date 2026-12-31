---
title: Compared with SQLite
description: What StarlingDB does and does not do next to SQLite.
---

Like SQLite, each copy of a StarlingDB database is one file. Your app reads and writes it directly,
and it has one writer. Unlike SQLite, StarlingDB stores JSON records, not tables. It has no SQL,
and its copies merge.

|                                     | StarlingDB                                                                                                          | SQLite                                                                    |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| Data                                | JSON records in named collections                                                                                   | Tables, queried with SQL                                                  |
| Transactions                        | Yes                                                                                                                 | Yes                                                                       |
| Filters                             | Equals, not equal, ranges, `in`, starts with, ends with, substrings, array contains, fields inside objects, and, or | All of those, `like`, and matching without case                           |
| Sort                                | Any number of fields, then ID                                                                                       | Any expressions                                                           |
| Limit, offset, count                | Yes                                                                                                                 | Yes                                                                       |
| Sum, min, max, average              | No                                                                                                                  | Yes                                                                       |
| Joins                               | No                                                                                                                  | Yes                                                                       |
| Indexes                             | No. Every query reads its whole collection                                                                          | Yes                                                                       |
| Unique and foreign-key constraints  | No                                                                                                                  | Yes                                                                       |
| Full-text search                    | No                                                                                                                  | Yes                                                                       |
| Concurrent readers                  | No                                                                                                                  | Yes                                                                       |
| In memory                           | Yes                                                                                                                 | Yes                                                                       |
| In a browser                        | Yes, with the npm package                                                                                           | Yes, with its WebAssembly build                                           |
| Merge between copies                | Yes, field by field, in any order                                                                                   | No. Its session extension records changes, but you must resolve conflicts |
| A quick check that two copies match | Yes, compare their roots (a short code that sums up every record)                                                   | No                                                                        |
