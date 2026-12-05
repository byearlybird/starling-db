# @starlingdb/cloudflare

starlingdb in Cloudflare Durable Objects: `durableFile` keeps a database's file in an object's
SQLite storage, and `SyncedObject` is the object devices sync with, over the protocol in
`@starlingdb/core/http`. The [main README](../../README.md#syncing-through-a-server) shows both.

```bash
bun run --filter @starlingdb/core build
bun run --filter @starlingdb/cloudflare build
bun run --filter @starlingdb/cloudflare test   # bundles tests/worker.js with wrangler, and runs it in Miniflare
```
