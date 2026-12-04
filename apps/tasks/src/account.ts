// Who this browser is. An account is a random key: whoever has it has the account, so a second
// device joins by opening a link that carries it. There is no sign-up and no password.

/**
 * The account this browser uses: the one in the link it was opened with (`#account=…`), else the
 * one it used last, else a new one. The key goes after `#`, which browsers never send to a server.
 */
export function accountKey(): string {
  const saved = localStorage.getItem("account");
  const linked = new URLSearchParams(location.hash.slice(1)).get("account");
  history.replaceState(null, "", location.pathname); // keep the key out of the address bar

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

/** The link that opens this account on another device. */
export function accountLink(key: string): string {
  return `${location.origin}/#account=${key}`;
}

function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
