pub const HELP: &str = r#"starlingdb: read, write, branch, diff and merge StarlingDB files.

Every command prints JSON on stdout. `dump` prints one value per line, and the others print one
value. If a command fails, it prints the error on stderr and exits 1. If you call a command the
wrong way, it exits 2.

  starlingdb describe <file>                what the file holds: collections, fields, sample records
  starlingdb get <file> <collection> <id>   one record
  starlingdb query <file> <collection> [<query>]
                                            records that match, as [{ id, values }]
  starlingdb write <file> [<writes>]        inserts, updates and deletes in one commit, and creates
                                            the file if it is missing
  starlingdb branch <file> <new-file>       a copy to work on, which remembers where it started
  starlingdb changes <file>                 what a branch has changed since it was made or merged
  starlingdb diff <file> <other-file>       the records two files hold differently
  starlingdb merge <file> <other-file> [--dry-run] [--base=<file>]
                                            merges the other file's records into the first
  starlingdb verify <file>                  checks the whole file for damage
  starlingdb dump <file>                    every record with its stamps, one per line

A query is JSON. Every part of it is optional:

  starlingdb query todos.starling todos '{ "where": { "done": false }, "orderBy": { "field": "due" }, "limit": 20 }'

  where     maps a field to the value it must equal, or to the tests it must pass:
            { "due": { "gte": "2026-11-01", "lt": "2026-12-01" } }
            tests: lt, lte, gt, gte, not, in, startsWith, endsWith, includes, contains (for arrays)
            an array of such objects matches the records that meet any one of them
  orderBy   { "field": "due", "direction": "desc" }, or an array of them
  offset, limit

Give the writes as a JSON array or as one object, either as an argument or on stdin:

  starlingdb write todos.starling '[
    { "op": "insert", "collection": "todos", "id": "t1", "values": { "title": "Buy milk", "done": false } },
    { "op": "update", "collection": "todos", "id": "t1", "values": { "done": true } },
    { "op": "delete", "collection": "todos", "id": "t1" }
  ]'

  `write` writes all of them, or none. An update sets only the fields it names. An insert fails if
  its ID is in use. A deleted ID can never be used again.

To work on a copy and bring the work back:

  starlingdb branch todos.starling mine.starling
  starlingdb write mine.starling '...'
  starlingdb changes mine.starling               # what the copy changed
  starlingdb merge todos.starling mine.starling --dry-run
  starlingdb merge todos.starling mine.starling

  Copies merge in any order and end with the same records. `root` shows this. Two files with the
  same root hold the same records. When two copies set the same field, the write that saw more of
  the record's history wins. So a write made after a merge wins over the writes merged in. Two
  copies may each make the record's next write without seeing the other's. Then the names in
  their stamps decide which one wins. Every copy picks the same winner, and which write came
  first does not matter. A deletion wins over every write.

A merge never stops to ask you. When both copies changed the same field, the rule above keeps one
write and drops the other. A deletion drops every edit of its record. `merge` lists what it drops
in `conflicts`. With `--dry-run`, it lists them before anything is written. Each entry looks like
  { collection, id, field, base, ours, theirs, kept }      both sides set `field` since `base`
  { collection, id, deletedBy, dropped, kept }              one side deleted what the other edited
where ours is the first file and theirs is the other. `kept` names the side that wins. `base` is
the field's value at the start. It is left out for a record that is new on both sides. `dropped`
holds the fields that the deletion drops. To tell an edit from a value that is only older, the
merge needs the point where the two files started. That is the `--base` file. Without it, the
merge uses the `.base` that `branch` left beside the other file, or else the one beside the first
file. The merge names the file it used in its own `base`.
When neither file is a branch, `base` and `conflicts` are null.

In `changes`, `diff` and `merge`, a record looks like
  { collection, id, before, after, fields: { <name>: { before, after } } }
where `before` and `after` are "live", "deleted" or "absent". `fields` holds each field whose
value differs. It leaves out the side that lacks the field. For `diff`, before is the first file
and after is the second. For `merge`, they are the first file before and after the merge.

Each `write` stamps its fields with a name that only that run uses. So a file that you copy in any
way, with `branch`, `cp` or git, can merge with the copy it came from. A branch also keeps the file
as it started in `<file>.base`, for `changes` and `merge` to compare with. It keeps the path of the
file it came from in `<file>.base.from`. A merge either way between the branch and that file moves
the `.base` to where the two then agree, and says so in `baseMoved`. So the next merge reports only
what is new. A merge with any other file, or one given `--base`, moves nothing. Delete both of
these files once the branch is done.

If an ID or a write starts with `--`, put it after a lone `--`. A lone `--` ends the flags.

To have git merge database files with `starlingdb`, and show their changes as records:

  # .gitattributes
  *.starling merge=starling diff=starling
  # once in each clone
  git config merge.starling.driver 'starlingdb merge %A %B --base=%O >&2'
  git config diff.starling.textconv 'starlingdb dump'
"#;
