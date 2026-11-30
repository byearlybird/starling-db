// A whole sync server: one Durable Object for each user, holding a copy of that user's database
// that each of their devices syncs with.
//
//   bun run --filter starlingdb build
//   cd examples/cloudflare && bunx wrangler@4 dev
//   bun devices.ts http://localhost:8787        # in another terminal: two devices, syncing
//
// `devices.ts` is the other side: what an app does on each device.
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile } from "../../packages/ts/dist/cloudflare.js"; // in an app: "starlingdb/cloudflare"

export class UserDb extends DurableObject {
  // The object's SQLite storage as the database's file. An object runs one call at a time and
  // `Db` is synchronous, so nothing comes between a request's merge and its answer.
  db = new Db(durableFile(this.ctx.storage), "server");

  /** One round of sync with one device: `request` is what its `db.sync` sent. */
  sync(request) {
    return answerSync(this.db, request);
  }
}

export default {
  async fetch(request, env) {
    // POST /sync/<user>. Here the user is whoever the path names, which lets anyone read and write
    // anyone's data: a real server takes the user from a session or a token it has checked, and
    // the device's name from what it knows of that user's devices.
    const [, action, user] = new URL(request.url).pathname.split("/");
    if (action !== "sync" || !user || request.method !== "POST") return new Response("not found", { status: 404 });
    const copy = env.USER_DB.get(env.USER_DB.idFromName(user));
    return Response.json(await copy.sync(await request.json()));
  },
};
