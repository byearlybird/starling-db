import { generateSecret } from "@starlingdb/core";
import { base64url } from "./base64";

const linked = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname); // Keep secrets out of the address bar.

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

export function personLink(secret: string): string {
  return `${location.origin}/#me=${secret}`;
}

export function linkedProject(): string | undefined {
  return linked.get("join") ?? undefined;
}
