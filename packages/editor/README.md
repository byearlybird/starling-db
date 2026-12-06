# @starlingdb/editor

An in-page editor for a StarlingDB database, or for a database file opened from disk. With it you
can:

- browse the collections, and see one collection's records as documents
- filter and sort records with the API's `where` and `orderBy`
- edit, add and delete records in place
- merge in another copy of the database

It is styled with Starling Mono, so the page must load Starling Mono's tokens and stylesheet.

```sh
pnpm --filter @starlingdb/editor build
pnpm --filter @starlingdb/editor test
```

`src/index.ts` holds the entry point, `mount(element, db, name)`. `src/render.ts` builds its DOM.
`src/query.ts` and `src/edit.ts` hold the pure parts. The docs site's `/editor` page mounts the
editor on a demo database.
