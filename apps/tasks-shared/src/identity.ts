// Who this browser is. A person is a random key: whoever has it is that person, so their second
// device joins by opening a link that carries it. There is no sign-up and no password. Links go
// after `#`, which browsers never send to a server.

const linked = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname); // keep keys and invites out of the address bar

/** The person this browser is: the one in the link it was opened with (`#key=…`), else the one it was last, else a new one. */
export function personKey(): string {
  const saved = localStorage.getItem("key");
  const fromLink = linked.get("key");
  if (fromLink && fromLink !== saved) {
    if (!saved || confirm("Switch this browser to the person in the link?")) {
      localStorage.setItem("key", fromLink);
      return fromLink;
    }
  }
  if (saved) return saved;
  const key = base64url(crypto.getRandomValues(new Uint8Array(16)));
  localStorage.setItem("key", key);
  return key;
}

/** The link that makes another device this person. */
export function keyLink(key: string): string {
  return `${location.origin}/#key=${key}`;
}

/** The invite in the link this page was opened with (`#invite=<project>.<code>`), if any. */
export function linkedInvite(): { project: string; code: string } | undefined {
  const [project, code] = linked.get("invite")?.split(".") ?? [];
  return project && code ? { project, code } : undefined;
}

function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
