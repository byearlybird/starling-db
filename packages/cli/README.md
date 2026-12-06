# @starlingdb/cli

`starlingdb` is a command line tool for [StarlingDB](https://starlingdb.dev) database files. It
reads, writes, diffs and merges them. It is built for people and for coding agents: every command
prints JSON, and a command opens the file only while it runs, so several programs can take turns on
one file.

StarlingDB is in alpha. Its file format and this tool's output can still change.

## Install

It runs on Node 20 or later, and on Bun.

```bash
npm install -g @starlingdb/cli    # installs `starlingdb`
npx @starlingdb/cli help          # or run it without installing
bunx @starlingdb/cli help
```

## Use

```bash
starlingdb write todos.starling '{ "op": "insert", "collection": "todos", "id": "t1", "values": { "title": "Buy milk", "done": false } }'
starlingdb describe todos.starling       # collections, their fields, sample records and the root
starlingdb query todos.starling todos '{ "where": { "done": false } }'
starlingdb get todos.starling todos t1
```

`write` creates the file if it is missing. It takes one write or an array of them, as an argument
or on stdin, and writes all of them or none.

## Commands

| Command                                                 | What it does                                                |
| ------------------------------------------------------- | ----------------------------------------------------------- |
| `describe <file>`                                       | What the file holds: collections, fields and sample records |
| `get <file> <collection> <id>`                          | One record                                                  |
| `query <file> <collection> [<query>]`                   | The records that match, as `[{ id, values }]`               |
| `write <file> [<writes>]`                               | Inserts, updates and deletes in one commit                  |
| `diff <file> <other-file>`                              | The records two files hold differently, field by field      |
| `merge <file> <other-file> [--dry-run] [--base=<file>]` | Merges the other file's records into the first              |
| `verify <file>`                                         | Checks the whole file for damage                            |
| `dump <file>`                                           | Every record with its stamps, one per line                  |

`starlingdb help` documents the query and write JSON, and the shape of each command's output.

If a command fails, it prints the error on stderr and exits 1. If you call a command the wrong way,
it exits 2.

## Work on a copy

Any copy of a file merges with the file it came from. So to try a change, copy the file, edit the
copy, and merge it back:

```bash
cp todos.starling mine.starling
starlingdb write mine.starling '{ "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } }'
starlingdb diff todos.starling mine.starling     # what the two now hold differently
starlingdb merge todos.starling mine.starling --dry-run
starlingdb merge todos.starling mine.starling
rm mine.starling
```

Copy a file only while no command is writing to it.

Copies merge in any order and end with the same records. Two files with the same `root` hold the
same records.

## Conflicts

A merge never stops to ask you anything. When both files changed the same field, it keeps one write
and drops the other. A deletion drops every edit of its record.

To see what a merge drops, give it `--base=<file>`: a copy of the file as it was when the two files
last agreed. The merge then lists each dropped edit in `conflicts`. With `--dry-run`, it lists them
before anything is written. Without `--base`, `conflicts` is null.

## With git

Git cannot merge a database file as text, but it can hand the merge to `starlingdb`. It can also
show each commit's changes as records:

```bash
# .gitattributes, committed
*.starling merge=starling diff=starling

# once in each clone
git config merge.starling.driver 'starlingdb merge %A %B --base=%O >&2'
git config diff.starling.textconv 'starlingdb dump'
```
