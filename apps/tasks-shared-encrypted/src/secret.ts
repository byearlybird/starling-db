// The person's secret: 32 random bytes that seal their home database, which lists their projects
// and holds each project's own secret. Every device of the person has the same one, and the
// server never gets it. Links carry secrets after `#`, which browsers never send to a server.
import { generateSecret } from "@starlingdb/core";
import { base64url } from "./base64";

const linked = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname); // keep secrets out of the address bar

/** The person's secret: the one in the link this page was opened with (`#me=…`), else the one used last, else a new one. */
export function personSecret(): string {
  const saved = localStorage.getItem("secret");
  const fromLink = linked.get("me");
  if (fromLink && fromLink !== saved) {
    if (!saved || confirm("Switch this browser to the person in the link?")) {
      localStorage.setItem("secret", fromLink);
      return fromLink;
    }
  }
  if (saved) return saved;
  const secret = base64url(generateSecret());
  localStorage.setItem("secret", secret);
  return secret;
}

/** The link that makes another device this person. */
export function personLink(secret: string): string {
  return `${location.origin}/#me=${secret}`;
}

/** The project secret in the link this page was opened with (`#join=…`), if any. */
export function linkedProject(): string | undefined {
  return linked.get("join") ?? undefined;
}
