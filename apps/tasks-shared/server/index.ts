import { SyncedObject } from "@starlingdb/cloudflare";
import { base64url, personOf } from "./person";

type Env = { HOMES: DurableObjectNamespace<Home>; PROJECTS: DurableObjectNamespace<Project> };

export class Home extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-shared-home"); // The name this copy writes under. No device may use the same name.
  }

  // A membership is never deleted, because a deleted ID can't be inserted again and the person may
  // be invited back.
  setMembership(project: string, member: boolean) {
    if (this.db.get("projects", project)) this.db.update("projects", project, { member });
    else this.db.insert("projects", project, { member });
    this.changed();
  }
}

export type Member = { person: string; name: string; owner: boolean };

const INVITE_DAYS = 7;

export class Project extends SyncedObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env, "tasks-shared-project"); // The name this copy writes under. No device may use the same name.
  }

  members(): Member[] {
    return this.ctx.storage.kv.get<Member[]>("members") ?? [];
  }

  isMember(person: string) {
    return this.members().some((member) => member.person === person);
  }

  membersFor(person: string): Member[] | undefined {
    return this.isMember(person) ? this.members() : undefined;
  }

  create(owner: Member, name: string) {
    if (this.members().length) throw new Error("the project exists");
    this.ctx.storage.kv.put("members", [owner]);
    this.db.insert("info", "project", { name });
  }

  // `X-Person` is set by the Worker below, never taken from the device.
  async fetch(request: Request) {
    const person = request.headers.get("X-Person")!;
    if (!this.isMember(person)) return new Response("not a member", { status: 403 });
    // The socket is tagged with the person, so `remove` can close theirs.
    return request.headers.get("Upgrade") === "websocket"
      ? this.accept(person)
      : super.fetch(request);
  }

  invite(person: string): string | undefined {
    if (!this.isMember(person)) return undefined;
    const code = randomKey();
    const invites = this.ctx.storage.kv.get<Record<string, number>>("invites") ?? {};
    invites[code] = Date.now() + INVITE_DAYS * 24 * 60 * 60 * 1000;
    this.ctx.storage.kv.put("invites", invites);
    return code;
  }

  join(code: string, person: string, name: string): boolean {
    const invites = this.ctx.storage.kv.get<Record<string, number>>("invites") ?? {};
    const expires = invites[code];
    delete invites[code];
    this.ctx.storage.kv.put("invites", invites);
    if (!expires || expires < Date.now()) return false;
    if (!this.isMember(person))
      this.ctx.storage.kv.put("members", [...this.members(), { person, name, owner: false }]);
    return true;
  }

  // The owner may remove anyone else. A member may remove only themselves.
  remove(by: string, person: string): boolean {
    const members = this.members();
    const remover = members.find((member) => member.person === by);
    const removed = members.find((member) => member.person === person);
    if (!remover || !removed || removed.owner || !(remover.owner || by === person)) return false;
    this.ctx.storage.kv.put(
      "members",
      members.filter((member) => member !== removed),
    );
    for (const socket of this.ctx.getWebSockets(person)) socket.close(1000, "removed");
    return true;
  }
}

// 16 random bytes in base64url.
const KEY = /^[A-Za-z0-9_-]{22}$/;

function randomKey() {
  return base64url(crypto.getRandomValues(new Uint8Array(16)));
}

const forbidden = () => new Response("forbidden", { status: 403 });

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    // A browser's socket cannot send headers, so for sockets the key comes in the query.
    const key =
      url.searchParams.get("key") ?? request.headers.get("Authorization")?.replace(/^Bearer /, "");
    if (!key || !KEY.test(key)) return new Response("no key", { status: 401 });
    const person = await personOf(key);
    const home = (who: string) => env.HOMES.get(env.HOMES.idFromName(who));
    const project = (id: string) => env.PROJECTS.get(env.PROJECTS.idFromName(id));
    const isSocket = request.headers.get("Upgrade") === "websocket";
    const route = `${request.method} ${url.pathname}`;
    let match: RegExpMatchArray | null;

    if (route === "POST /api/home/sync" || (route === "GET /api/home/live" && isSocket))
      return home(person).fetch(request);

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
        if (!(await stub.join(code, person, name)))
          return new Response("that invite was used or has expired", { status: 410 });
        await home(person).setMembership(id, true);
        return Response.json({ id });
      }
      if (action === "members" && other && request.method === "DELETE") {
        if (!(await stub.remove(person, other))) return forbidden();
        await home(other).setMembership(id, false);
        return new Response(null, { status: 204 });
      }
    }
    return new Response("not found", { status: 404 });
  },
} satisfies ExportedHandler<Env>;
