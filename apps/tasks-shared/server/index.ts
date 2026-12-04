// The server: a Durable Object for each person (their home database: which projects they're in,
// and their profile) and one for each project (its tasks, its members and its invites).
//
// Who may sync a project is the server's to say: the member list lives in the project object's
// own storage, beside the database rather than in it, so no member can edit it by syncing.
import { DurableObject } from "cloudflare:workers";
import { Db, answerSync, durableFile, type SyncRequest } from "starlingdb/cloudflare";
import { base64url, personOf } from "./person";

type Env = { HOMES: DurableObjectNamespace<Home>; PROJECTS: DurableObjectNamespace<Project> };

/** A database that devices sync with, and that tells their open sockets when it changed. */
class Synced extends DurableObject<Env> {
  db = new Db(durableFile(this.ctx.storage), "server");

  protected answer(request: SyncRequest) {
    const before = this.db.root();
    const reply = answerSync(this.db, request);
    if (this.db.root() !== before) this.poke();
    return reply;
  }

  protected poke() {
    for (const socket of this.ctx.getWebSockets()) socket.send("changed");
  }

  /** A device's socket, tagged with the person it is for. Hibernatable: the object can sleep while it's open. */
  protected accept(person: string) {
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server, [person]);
    return new Response(null, { status: 101, webSocket: client });
  }
}

/** A person's home database: `projects` (written by the server only) and `profile` (theirs). */
export class Home extends Synced {
  sync(request: SyncRequest) {
    return this.answer(request);
  }

  async fetch() {
    return this.accept("me");
  }

  /** Puts a project in the person's list, or marks it left. IDs are never reused once deleted, so it's never deleted. */
  setMembership(project: string, member: boolean) {
    if (this.db.get("projects", project)) this.db.update("projects", project, { member });
    else this.db.insert("projects", project, { member });
    this.poke();
  }
}

export type Member = { person: string; name: string; owner: boolean };

const INVITE_DAYS = 7;

/** A project's database (`info` and `tasks`), with its member list and invites kept beside it. */
export class Project extends Synced {
  members(): Member[] {
    return this.ctx.storage.kv.get<Member[]>("members") ?? [];
  }

  isMember(person: string) {
    return this.members().some((member) => member.person === person);
  }

  /** The member list, if `person` is on it. */
  membersFor(person: string): Member[] | undefined {
    return this.isMember(person) ? this.members() : undefined;
  }

  create(owner: Member, name: string) {
    if (this.members().length) throw new Error("the project exists");
    this.ctx.storage.kv.put("members", [owner]);
    this.db.insert("info", "project", { name });
  }

  /** One request of a member's sync; `undefined` for anyone else. */
  sync(person: string, request: SyncRequest) {
    return this.isMember(person) ? this.answer(request) : undefined;
  }

  async fetch(request: Request) {
    const person = request.headers.get("X-Person")!;
    return this.isMember(person) ? this.accept(person) : new Response("not a member", { status: 403 });
  }

  /** A new invite code, good for one person, for a week. */
  invite(person: string): string | undefined {
    if (!this.isMember(person)) return undefined;
    const code = randomKey();
    const invites = this.ctx.storage.kv.get<Record<string, number>>("invites") ?? {};
    invites[code] = Date.now() + INVITE_DAYS * 24 * 60 * 60 * 1000;
    this.ctx.storage.kv.put("invites", invites);
    return code;
  }

  /** Spends the invite `code` to add `person`. Whether it was good. */
  join(code: string, person: string, name: string): boolean {
    const invites = this.ctx.storage.kv.get<Record<string, number>>("invites") ?? {};
    const expires = invites[code];
    delete invites[code];
    this.ctx.storage.kv.put("invites", invites);
    if (!expires || expires < Date.now()) return false;
    if (!this.isMember(person)) this.ctx.storage.kv.put("members", [...this.members(), { person, name, owner: false }]);
    return true;
  }

  /** `by` removes `person`: the owner removes anyone else, and a member can leave. Whether it was allowed. */
  remove(by: string, person: string): boolean {
    const members = this.members();
    const remover = members.find((member) => member.person === by);
    const removed = members.find((member) => member.person === person);
    if (!remover || !removed || removed.owner || !(remover.owner || by === person)) return false;
    this.ctx.storage.kv.put("members", members.filter((member) => member !== removed));
    for (const socket of this.ctx.getWebSockets(person)) socket.close(1000, "removed");
    return true;
  }
}

// ---- the routes ----

/** A person's key is 16 random bytes in base64url: whoever has it is that person. */
const KEY = /^[A-Za-z0-9_-]{22}$/;

function randomKey() {
  return base64url(crypto.getRandomValues(new Uint8Array(16)));
}

const forbidden = () => new Response("forbidden", { status: 403 });

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // Sockets cannot send headers from a browser, so the key comes in the query there.
    const key = url.searchParams.get("key") ?? request.headers.get("Authorization")?.replace(/^Bearer /, "");
    if (!key || !KEY.test(key)) return new Response("no key", { status: 401 });
    const person = await personOf(key);
    const home = (who: string) => env.HOMES.get(env.HOMES.idFromName(who));
    const project = (id: string) => env.PROJECTS.get(env.PROJECTS.idFromName(id));
    const isSocket = request.headers.get("Upgrade") === "websocket";
    const route = `${request.method} ${url.pathname}`;
    let match: RegExpMatchArray | null;

    // The person's home database.
    if (route === "POST /api/home/sync") return Response.json(await home(person).sync(await request.json()));
    if (route === "GET /api/home/live" && isSocket) return home(person).fetch(request);

    // A new project, with the person as its owner.
    if (route === "POST /api/projects") {
      const { name, ownerName } = await request.json<{ name: string; ownerName: string }>();
      const id = randomKey();
      await project(id).create({ person, name: ownerName, owner: true }, name);
      await home(person).setMembership(id, true);
      return Response.json({ id });
    }

    if ((match = url.pathname.match(/^\/api\/projects\/([\w-]{22})\/(\w+)(?:\/([\w-]{22}))?$/))) {
      const [, id, action, other] = match;
      const stub = project(id);

      if (action === "sync" && request.method === "POST") {
        const reply = await stub.sync(person, await request.json());
        return reply ? Response.json(reply) : forbidden();
      }
      if (action === "live" && isSocket) {
        const headers = new Headers(request.headers);
        headers.set("X-Person", person);
        return stub.fetch(new Request(request, { headers }));
      }
      if (action === "members" && request.method === "GET") {
        const members = await stub.membersFor(person);
        return members ? Response.json(members) : forbidden();
      }
      if (action === "invites" && request.method === "POST") {
        const code = await stub.invite(person);
        return code ? Response.json({ code }) : forbidden();
      }
      if (action === "join" && request.method === "POST") {
        const { code, name } = await request.json<{ code: string; name: string }>();
        if (!(await stub.join(code, person, name))) return new Response("that invite was used or has expired", { status: 410 });
        await home(person).setMembership(id, true);
        return Response.json({ id });
      }
      // Removing a member, or leaving: the person's devices hear it through their home database.
      if (action === "members" && other && request.method === "DELETE") {
        if (!(await stub.remove(person, other))) return forbidden();
        await home(other).setMembership(id, false);
        return new Response(null, { status: 204 });
      }
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
