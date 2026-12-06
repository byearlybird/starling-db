export function accountKey(): string {
  const saved = localStorage.getItem("account");
  const linked = new URLSearchParams(location.hash.slice(1)).get("account");
  history.replaceState(null, "", location.pathname); // Keep the key out of the address bar.

  if (linked && linked !== saved) {
    if (!saved || confirm("Switch this browser to the account in the link?")) {
      localStorage.setItem("account", linked);
      return linked;
    }
  }
  if (saved) return saved;
  const key = base64url(crypto.getRandomValues(new Uint8Array(16)));
  localStorage.setItem("account", key);
  return key;
}

export function accountLink(key: string): string {
  return `${location.origin}/#account=${key}`;
}

function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}
