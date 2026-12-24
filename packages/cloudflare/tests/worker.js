// The Worker that tests/cloudflare.js runs in the Workers runtime. It is a Durable Object that
// holds a server's copy and checks its file against a model file.
import { DurableObject } from "cloudflare:workers";
import { Db, SyncedObject, durableFile } from "@starlingdb/cloudflare";
import { checkFile } from "@starlingdb/core/testing";

export class Copy extends DurableObject {
  #db;

  /** Opened at first use, because the objects that check a file hold no database. */
  get db() {
    return (this.#db ??= new Db(durableFile(this.ctx.storage), "server"));
  }

  sync(request) {
    return this.db.answerSync(request);
  }

  inspect() {
    this.db.verify();
    return { root: this.db.root(), count: this.db.count("todos") };
  }

  /**
   * Checks the object's file against a model file, then opens it again.
   * With `pageBytes`, the file first gets the layout that a version with pages of that size would
   * have left. This version must read and write that file as it is.
   * Small pages also test many more page edges with the same steps.
   */
  checkFile(steps, span, pageBytes) {
    if (pageBytes) {
      durableFile(this.ctx.storage); // Makes the tables.
      this.ctx.storage.sql.exec("UPDATE starling_file SET page_bytes = ?", pageBytes);
    }
    const model = checkFile(durableFile(this.ctx.storage), { steps, span, seed: pageBytes ?? 0 });
    const again = durableFile(this.ctx.storage);
    const held = new Uint8Array(model.length + 1);
    if (
      again.read(held, { at: 0 }) !== model.length ||
      held.subarray(0, model.length).some((byte, index) => byte !== model[index])
    ) {
      throw new Error("the file opened again differs from the model");
    }
    const [{ pages, longest }] = this.ctx.storage.sql
      .exec("SELECT COUNT(*) AS pages, MAX(LENGTH(bytes)) AS longest FROM starling_pages")
      .toArray();
    return { pages, longest };
  }
}

/** `SyncedObject` extended as an app would, with its own method that writes to the copy. */
export class Shared extends SyncedObject {
  constructor(ctx, env) {
    super(ctx, env, "server");
  }

  add(id, title) {
    this.db.insert("todos", id, { title });
    this.changed();
  }

  isDestroyed() {
    return this.destroyed;
  }
}

export default {
  async fetch(request, env) {
    const [, name, method] = new URL(request.url).pathname.split("/");
    // A device's own requests go to the object unchanged. The object answers both a sync and a socket.
    if (name === "shared" && method === "device")
      return env.SHARED.get(env.SHARED.idFromName("shared")).fetch(request);
    if (name === "shared") {
      try {
        return Response.json(
          (await env.SHARED.get(env.SHARED.idFromName("shared"))[method](
            ...(await request.json()),
          )) ?? null,
        );
      } catch (error) {
        return new Response(String(error), { status: 500 });
      }
    }
    const copy = env.COPY.get(env.COPY.idFromName(name));
    try {
      return Response.json(await copy[method](...(await request.json())));
    } catch (error) {
      return new Response(String(error), { status: 500 });
    }
  },
};
