// Who has a key, as others see them. The server and the app both work it out, and the two must
// agree, so it lives here and both import it.

/** A hash of the key, so the key itself stays with its owner's devices. */
export async function personOf(key: string) {
  return base64url(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(key)))).slice(0, 22);
}

export function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
