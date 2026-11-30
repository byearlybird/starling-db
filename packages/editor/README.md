# starlingdb-editor

An editor for a starlingdb database, or a file opened from disk: collections, bookmarks, and one
collection's records as documents, filtered and sorted with the API's `where` and `orderBy`, and
edited, added and deleted in place, with another copy merged in. Styled with
Starling Mono, whose tokens and stylesheet the page must load.

```sh
bun run --filter starlingdb-editor build
bun run --filter starlingdb-editor test
```

`src/index.ts` is `mount(element, db, name)`, `src/render.ts` builds its DOM, and `src/query.ts`
and `src/edit.ts` hold the pure parts. The docs site's
`/editor` page mounts it on a demo database.
