# Features, beside SQLite

StarlingDB is an embedded database, as SQLite is, but it stores JSON records rather than tables,
has no SQL, and its copies merge. This is what each does.

| Feature                                              | StarlingDB                          | SQLite                       |
| ---------------------------------------------------- | ----------------------------------- | ---------------------------- |
| Insert, get, delete by ID                            | ✅                                  | ✅                           |
| Partial update                                       | ✅ per field                        | ✅                           |
| Upsert                                               | ❌ insert fails on a used ID        | ✅                           |
| Reuse a deleted ID                                   | ❌ retired for good                 | ✅                           |
| Equality and range filters                           | ✅                                  | ✅                           |
| Not equal, `in` a list                               | ✅                                  | ✅                           |
| Starts with, ends with, substring (strings, by case) | ✅                                  | ✅                           |
| And / or                                             | ✅ any nesting                      | ✅ any nesting               |
| `like` patterns, matching without case               | ❌                                  | ✅                           |
| Filter on what an array contains                     | ✅ arrays of scalars                | ✅ via JSON functions        |
| Filter on fields of nested objects                   | ❌                                  | ✅ via JSON functions        |
| Sort                                                 | ✅ any number of fields, then ID    | ✅ any number of expressions |
| Limit and offset                                     | ✅                                  | ✅                           |
| Cursor paging                                        | ❌                                  | ✅                           |
| Count of matches                                     | ✅                                  | ✅                           |
| Count grouped by a field                             | ✅                                  | ✅                           |
| Listing what the file holds                          | ✅ collections                      | ✅ `sqlite_schema`           |
| Export to bytes and open from bytes                  | ✅                                  | ✅ serialize and deserialize |
| Sum, min, max, average                               | ❌                                  | ✅                           |
| Joins                                                | ❌                                  | ✅                           |
| Select only some fields                              | ❌ whole records                    | ✅                           |
| Secondary indexes                                    | ❌ every query scans its collection | ✅                           |
| Unique and foreign-key constraints                   | ❌                                  | ✅                           |
| Atomic transactions                                  | ✅                                  | ✅                           |
| In memory                                            | ✅                                  | ✅                           |
| Savepoints                                           | ❌                                  | ✅                           |
| Concurrent readers                                   | ❌                                  | ✅                           |
| Change notifications                                 | ❌ a merge returns what it changed  | ✅ hooks                     |
| Full-text search                                     | ❌                                  | ✅                           |
| Merge between copies                                 | ✅ field by field                   | ❌                           |
| Diff two copies cheaply                              | ✅                                  | ❌                           |
| Checksums on stored data                             | ✅                                  | ❌ not by default            |
| Checking a whole file for damage                     | ✅ `verify`                         | ✅ `PRAGMA integrity_check`  |
