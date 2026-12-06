import { generateSecret } from "@starlingdb/core";

export function loadSecret(): Uint8Array {
  const saved = localStorage.getItem("secret");
  const linked = new URLSearchParams(location.hash.slice(1)).get("secret");
  history.replaceState(null, "", location.pathname); // Keep the secret out of the address bar.

  if (linked && linked !== saved) {
    if (!saved || confirm("Switch this browser to the tasks in the link?")) {
      localStorage.setItem("secret", linked);
      return unbase64url(linked);
    }
  }
  if (saved) return unbase64url(saved);
  const secret = generateSecret();
  localStorage.setItem("secret", base64url(secret));
  return secret;
}

export function secretLink(secret: Uint8Array): string {
  return `${location.origin}/#secret=${base64url(secret)}`;
}

export function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

function unbase64url(text: string): Uint8Array {
  return Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (char) =>
    char.charCodeAt(0),
  );
}
