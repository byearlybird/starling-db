// The Worker that tests/cloudflare.js runs in the Workers runtime: a Durable Object that holds a
// server's copy, and checks its file against a model of one.
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile } from "../dist/cloudflare.js";
import { checkFile } from "./file-model.js";

export class Copy extends DurableObject {
  #db;

  /** Opened at its first use: the objects that check a file hold no database. */
  get db() {
    return (this.#db ??= new Db(durableFile(this.ctx.storage), "server"));
  }

  sync(request) {
    return answerSync(this.db, request);
  }

  inspect() {
    this.db.verify();
    return { root: this.db.root(), bookmarks: this.db.bookmarks(), count: this.db.count("todos") };
  }

  /**
   * Checks the object's file against a model of one, then opens it again. With `pageBytes`, the
   * file first gets the layout that a version with pages of that size would have left. This version
   * must read and write that file as it is. Small pages also put many more page edges under the
   * same steps.
   */
  checkFile(steps, span, pageBytes) {
    if (pageBytes) {
      durableFile(this.ctx.storage); // makes the tables
      this.ctx.storage.sql.exec("UPDATE starling_file SET page_bytes = ?", pageBytes);
    }
    const model = checkFile(durableFile(this.ctx.storage), { steps, span, seed: pageBytes ?? 0 });
    const again = durableFile(this.ctx.storage);
    const held = new Uint8Array(model.length + 1);
    if (again.read(held, { at: 0 }) !== model.length || held.subarray(0, model.length).some((byte, index) => byte !== model[index])) {
      throw new Error("the file opened again differs from the model");
    }
    const [{ pages, longest }] = this.ctx.storage.sql.exec("SELECT COUNT(*) AS pages, MAX(LENGTH(bytes)) AS longest FROM starling_pages").toArray();
    return { pages, longest };
  }
}

export default {
  async fetch(request, env) {
    const [, name, method] = new URL(request.url).pathname.split("/");
    const copy = env.COPY.get(env.COPY.idFromName(name));
    try {
      return Response.json(await copy[method](...(await request.json())));
    } catch (error) {
      return new Response(String(error), { status: 500 });
    }
  },
};
