// The server: a Durable Object for each person (their home database: which projects they're in,
// and their profile) and one for each project (its tasks, its members and its invites).
//
// Who may sync a project is the server's to say: the member list lives in the project object's
// own storage, beside the database rather than in it, so no member can edit it by syncing.
import { SyncedObject } from "@starlingdb/cloudflare";
import { base64url, personOf } from "./person";

type Env = { HOMES: DurableObjectNamespace<Home>; PROJECTS: DurableObjectNamespace<Project> };

/** A person's home database: `projects` (written by the server only) and `profile` (theirs). */
export class Home extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-shared-home"); // the name this copy writes under: no device may share it
  }

  /** Puts a project in the person's list, or marks it left. IDs are never reused once deleted, so it's never deleted. */
  setMembership(project: string, member: boolean) {
    if (this.db.get("projects", project)) this.db.update("projects", project, { member });
    else this.db.insert("projects", project, { member });
    this.changed(); // tell the person's devices
  }
}

export type Member = { person: string; name: string; owner: boolean };

const INVITE_DAYS = 7;

/** A project's database (`info` and `tasks`), with its member list and invites kept beside it. */
export class Project extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-shared-project"); // the name this copy writes under: no device may share it
  }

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

  /** A member's sync or socket; 403 for anyone else. The Worker says who it is, in `X-Person`. */
  async fetch(request: Request) {
    const person = request.headers.get("X-Person")!;
    if (!this.isMember(person)) return new Response("not a member", { status: 403 });
    // The socket is tagged with the person, so `remove` can close theirs.
    return request.headers.get("Upgrade") === "websocket" ? this.accept(person) : super.fetch(request);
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
    if (route === "POST /api/home/sync" || (route === "GET /api/home/live" && isSocket)) return home(person).fetch(request);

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

      if ((action === "sync" && request.method === "POST") || (action === "live" && isSocket)) {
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
