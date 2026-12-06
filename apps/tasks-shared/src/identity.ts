const linked = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname); // Keep keys and invites out of the address bar.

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

export function keyLink(key: string): string {
  return `${location.origin}/#key=${key}`;
}

export function linkedInvite(): { project: string; code: string } | undefined {
  const [project, code] = linked.get("invite")?.split(".") ?? [];
  return project && code ? { project, code } : undefined;
}

function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}
