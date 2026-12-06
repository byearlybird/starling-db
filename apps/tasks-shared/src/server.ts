import { key } from "./client";

export type Member = { person: string; name: string; owner: boolean };

export const server = {
  async createProject(name: string, ownerName: string): Promise<string> {
    const { id } = await call("POST", "/api/projects", { name, ownerName });
    return id;
  },

  members: (id: string): Promise<Member[]> => call("GET", `/api/projects/${id}/members`),

  async invite(id: string) {
    const { code } = await call("POST", `/api/projects/${id}/invites`);
    return `${location.origin}/#invite=${id}.${code}`;
  },

  join: (id: string, code: string, name: string) =>
    call("POST", `/api/projects/${id}/join`, { code, name }),

  /** Removes a member. With this person's own ID, it leaves the project. */
  removeMember: (id: string, member: string) =>
    call("DELETE", `/api/projects/${id}/members/${member}`),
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
