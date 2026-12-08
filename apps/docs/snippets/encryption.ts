// The "End-to-end encryption" guide shows the regions of this file. `pnpm --filter docs check` checks their types.
import { generateSecret, importSecret, open } from "@starlingdb/core";
import type { DbError } from "@starlingdb/core";
import { httpExchange } from "@starlingdb/core/http";

type Todo = { title: string; done: boolean };
declare const device: string;
declare function askForTheSecretAgain(): void;

// #region sealed
// 32 bytes. Share them between the user's devices. Never send them to the server.
const bytes = generateSecret();
// The key that `open` takes. It never gives the bytes back.
const secret = await importSecret(bytes);

// "app.starling" holds the records in plain text, for queries.
// A second file, "app.starling.sealed", holds the same records sealed. That copy syncs.
const db = await open<{ todos: Todo }>("app.starling", { device, secret });

await db.insert("todos", crypto.randomUUID(), { title: "Buy milk", done: false });
await db.sync(httpExchange("https://example.com/sync")); // the same server as without encryption
// #endregion

declare const userId: string;
declare const passphrase: string;

// #region passphrase
// Turns a passphrase into a secret. A slow function makes each guess at the passphrase cost time.
// The salt must be the same on all of a user's devices, and different for each user.
async function secretFromPassphrase(passphrase: string, userId: string): Promise<Uint8Array> {
  const encode = (text: string) => new TextEncoder().encode(text);
  const key = await crypto.subtle.importKey("raw", encode(passphrase), "PBKDF2", false, [
    "deriveBits",
  ]);
  const bits = await crypto.subtle.deriveBits(
    { name: "PBKDF2", hash: "SHA-256", salt: encode(`my-app/${userId}`), iterations: 600_000 },
    key,
    256, // 32 bytes
  );
  return new Uint8Array(bits);
}

const fromPassphrase = await open<{ todos: Todo }>("app.starling", {
  device,
  secret: await importSecret(await secretFromPassphrase(passphrase, userId)),
});
// #endregion

// #region store
// A secret is bytes. To keep it, or to show it as a QR code, turn it into text and back.
const toText = (secret: Uint8Array) => btoa(String.fromCharCode(...secret));
const fromText = (text: string) => Uint8Array.from(atob(text), (char) => char.charCodeAt(0));
// #endregion

// #region wrong-secret
try {
  await db.sync(httpExchange("https://example.com/sync"));
} catch (error) {
  // This device's secret is not the one the user's other devices use. Nothing was sent.
  if ((error as DbError).code === "secret") askForTheSecretAgain();
  else throw error;
}
// #endregion

export { fromPassphrase, toText, fromText };
