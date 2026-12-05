pub const HELP: &str = r#"starlingdb: read, write, branch, diff and merge StarlingDB files.

Every command prints JSON on stdout: one value, or for `dump` one value a line. An error goes to
stderr and exits 1; a command that is not spelled right exits 2.

  starlingdb describe <file>                what the file holds: collections, fields, sample records
  starlingdb get <file> <collection> <id>   one record
  starlingdb query <file> <collection> [<query>]
                                            records that match, as [{ id, values }]
  starlingdb write <file> [<writes>]        inserts, updates and deletes in one commit; makes the file
  starlingdb branch <file> <new-file>       a copy to work on, which remembers where it started
  starlingdb changes <file>                 what a branch has changed since it was made or merged
  starlingdb diff <file> <other-file>       the records two files hold differently
  starlingdb merge <file> <other-file> [--dry-run] [--base=<file>]
                                            merges the other file's records into the first
  starlingdb verify <file>                  checks the whole file for damage
  starlingdb dump <file>                    every record with its stamps, one a line

A query is JSON, every part optional:

  starlingdb query todos.starling todos '{ "where": { "done": false }, "orderBy": { "field": "due" }, "limit": 20 }'

  where     a field maps to the value it must equal, or to tests it must pass:
            { "due": { "gte": "2026-11-01", "lt": "2026-12-01" } }
            tests: lt, lte, gt, gte, not, in, startsWith, endsWith, includes, contains (for arrays)
            an array of such objects matches records meeting any one of them
  orderBy   { "field": "due", "direction": "desc" }, or an array of them
  offset, limit

Writes are a JSON array, or one object, given as an argument or on stdin:

  starlingdb write todos.starling '[
    { "op": "insert", "collection": "todos", "id": "t1", "values": { "title": "Buy milk", "done": false } },
    { "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } },
    { "op": "delete", "collection": "todos", "id": "t1" }
  ]'

  All of them are written, or none. An update sets only the fields it names. An insert fails on an
  ID in use, and a deleted ID is never used again.

To work on a copy and bring the work back:

  starlingdb branch todos.starling mine.starling
  starlingdb write mine.starling '...'
  starlingdb changes mine.starling               # what the copy changed
  starlingdb merge todos.starling mine.starling --dry-run
  starlingdb merge todos.starling mine.starling

  Copies merge in any order and end with the same records, which `root` shows: two files with
  the same root hold the same records. When two copies set the same field, the write that saw
  more of the record's history wins: one made after a merge wins over the writes merged in. Two
  writes made apart, each the record's same next write, are settled by the names they were
  stamped with: the same way on every copy, but not by which came first. A deletion wins over
  every write.

Copies never stop a merge to ask: when both changed one field, one write is kept by the rule above
and the other dropped, and a deletion drops every edit of its record. `merge` lists what it drops in
`conflicts`, and `--dry-run` lists it before anything is written. Each reads
  { collection, id, field, base, ours, theirs, kept }      both sides set `field` since `base`
  { collection, id, deletedBy, dropped, kept }              one side deleted what the other edited
where ours is the first file, theirs the other, `kept` names the side that wins, `base` is the
field as it started (left out for a record new on both sides) and `dropped` holds the fields the
deletion drops. Telling an edit from a value that is only older needs where the two started: the
`--base` file, or else the `.base` that `branch` left beside the other file, or else beside the
first, which the merge names in its own `base`.
When neither file is a branch, `base` and `conflicts` are null.

In `changes`, `diff` and `merge`, a record reads
  { collection, id, before, after, fields: { <name>: { before, after } } }
where `before` and `after` are "live", "deleted" or "absent", and `fields` holds each field whose
value differs, without the side that lacks it. For `diff`, before is the first file and after the
second. For `merge`, they are the first file before and after the merge.

Each `write` stamps its fields with a name made for that run alone, so a file copied any way, by
`branch`, `cp` or git, merges with the copy it came from. A branch also keeps the file as it started
in `<file>.base`, for `changes` and `merge` to compare with, and the file it came from in
`<file>.base.from`. A merge either way between the branch and that file moves the `.base` to where
the two then agree, and says so in `baseMoved`, so the next merge reports only what is new; a
merge with any other file, or one given `--base`, moves nothing. Delete both once the branch is
done.

An ID or a write that starts with `--` goes after a lone `--`, which ends the flags.

With git, let `starlingdb` merge database files, and show their changes as records:

  # .gitattributes
  *.starling merge=starling diff=starling
  # once in each clone
  git config merge.starling.driver 'starlingdb merge %A %B --base=%O >&2'
  git config diff.starling.textconv 'starlingdb dump'
"#;
