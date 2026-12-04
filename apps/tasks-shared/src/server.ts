// What the server does, which a device can't: it makes projects and keeps their member lists.
// Each call that changes who's in a project changes the home databases it lists them in, so the
// page syncs its home after one.
import { key } from "./client";

/** As the server's member list has it: `person` is a hash of the person's key. */
export type Member = { person: string; name: string; owner: boolean };

export const server = {
  /** A new project, with this person as its owner. It needs a connection. */
  async createProject(name: string, ownerName: string): Promise<string> {
    const { id } = await call("POST", "/api/projects", { name, ownerName });
    return id;
  },

  members: (id: string): Promise<Member[]> => call("GET", `/api/projects/${id}/members`),

  /** A link that adds whoever opens it to the project, once, within a week. */
  async invite(id: string) {
    const { code } = await call("POST", `/api/projects/${id}/invites`);
    return `${location.origin}/#invite=${id}.${code}`;
  },

  join: (id: string, code: string, name: string) => call("POST", `/api/projects/${id}/join`, { code, name }),

  /** Removes `member` from the project; with this person's own ID, leaves it. */
  removeMember: (id: string, member: string) => call("DELETE", `/api/projects/${id}/members/${member}`),
};

async function call(method: string, path: string, body?: unknown) {
  const response = await fetch(path, {
    method,
    headers: { Authorization: `Bearer ${key}` },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!response.ok) throw new Error(await response.text());
  return response.status === 204 ? undefined : response.json();
}
