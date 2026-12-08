// End-to-end encrypted sync. The README's "Syncing end-to-end encrypted" section says what the
// server can and cannot see.
// The mirror is the database that syncs. A tree's hashes cover what the tree holds, so the copy
// that a server compares with must hold exactly what the server holds.
//
// In the mirror, every record is in one collection, `sealed`. Its ID is a keyed hash of the app
// record's collection and ID.
// A live record holds each of its fields under a keyed hash of the field's name, with the field's
// own stamp. So the mirror merges field by field, exactly as the app's database does.
// A field's value is the AES-GCM encryption of the field's name and JSON. The encryption is bound
// to the mirror ID, the hashed name and the stamp.
// One more field, `record`, seals the record's collection and ID.
// A deleted record is also `deleted` in the mirror, because a merge must see the deletion to let
// it win.
//
// A field seals to the same bytes on every device, every time, because its nonce is a keyed hash
// of what is sealed. This matters because two copies of the mirror hold the same records only if
// they hold the same bytes. For the same reason, a write seals its whole record again, including
// the fields it did not change.
// The server can tell that two fields are the same field of one record. It cannot tell that two
// fields of different records are the same field.
//
// Writes through the returned database are sealed into the mirror once they commit. A write can
// commit without being sealed, for example when a tab closes between the two steps. Such a write
// is sealed the next time the pair is opened, when `sealed` compares every record of the two.
//
// Every device of a user must use the same secret. A device with another secret could not open the
// records on the server, and the records it sealed could not be opened by any other device. So the
// mirror also holds a key check, `key/check`: a keyed hash of a fixed text, which is the same on
// every device with the same secret, and which tells nothing about the secret. Before a sync sends
// anything, it reads the server's key check. If the server holds another one, the sync stops with
// the code "secret", and the server is left as it was.
//
// An app reaches this through the `secret` option of `open` and `openInMemory`.
import { dbError } from "./error";
import type { SharedDb, Synced, SyncReply, SyncRequest } from "./index";
import { recordFields, recordText } from "./starlingdb.js";
import type { Change, Changed, Collections, RecordField, Tx, Untyped } from "./starlingdb.js";

const SEALED = "sealed";
const DELETED = "deleted";
/** The mirror record's field that seals its collection and ID, at a fixed stamp. */
const NAME = "record";
const NAME_STAMP = "0.sealed";
/** Where the mirror keeps its key check. The collection is not `sealed`, so nothing unseals it. */
const CHECK_COLLECTION = "key";
const CHECK_ID = "check";
const CHECK_KEY = `${CHECK_COLLECTION}/${CHECK_ID}`;

/**
 * What `open` and `openInMemory` give when they are passed a `secret`. It is `SharedDb`, with `sync`
 * syncing the sealed mirror. The separate sync steps are left out, because they would skip the
 * sealing.
 */
export type SealedDb<Schema extends Collections<Schema> = Untyped> = Omit<
  SharedDb<Schema>,
  "answerSync" | "askSync" | "finishSync"
> & {
  /** Syncs the mirror with the server's copy, then merges what it brought into the app's database. Returns what changed there. */
  sync(exchange: (request: SyncRequest) => Promise<SyncReply>): Promise<Synced>;
};

/**
 * Makes a new secret for the `secret` option of `open`: 32 random bytes. Share it between a user's
 * devices, and keep it from the server. Whoever has it can read the data, and without it the
 * server's copy cannot be read.
 *
 * @example
 * const secret = generateSecret();
 * const db = await open("app.starling", { device, secret });
 */
export function generateSecret(): Uint8Array {
  return crypto.getRandomValues(new Uint8Array(32));
}

/**
 * What the `secret` option takes: 32 bytes from `generateSecret`, or those bytes as a key from
 * `importSecret`. Both forms of one secret seal alike. `@starlingdb/worker` takes only the key.
 */
export type Secret = Uint8Array | CryptoKey;

/**
 * Imports a secret's 32 bytes as a key for the `secret` option: an HKDF key that can `deriveKey`.
 * Web Crypto never lets an HKDF key be extractable, so no script can read the bytes back out of it.
 * Keep the key, which IndexedDB stores as it is, and not the bytes.
 */
export async function importSecret(bytes: Uint8Array): Promise<CryptoKey> {
  checkSecret(bytes);
  return crypto.subtle.importKey("raw", bytes as Uint8Array<ArrayBuffer>, "HKDF", false, [
    "deriveKey",
  ]);
}

export function checkSecret(secret: Secret): void {
  if (ArrayBuffer.isView(secret)) {
    if (secret.length !== 32) throw dbError("invalid", "a secret is 32 bytes: see generateSecret");
    return;
  }
  // Checked by its fields, not by `instanceof`, so a key from another realm passes too.
  const key = secret as Partial<CryptoKey>;
  if (key.algorithm?.name !== "HKDF" || !key.usages?.includes("deriveKey")) {
    throw dbError(
      "invalid",
      'a secret that is a CryptoKey is an HKDF key with the usage "deriveKey": see importSecret',
    );
  }
}

/**
 * Wraps `app` so that its records sync sealed, through `mirror`.
 * Both databases belong to this device and must be opened with the same device name.
 * `secret` must be the same on all of the user's devices.
 * Resolves once every record agrees between the two databases.
 */
export async function sealed<Schema extends Collections<Schema> = Untyped>(
  app: SharedDb<Schema>,
  mirror: SharedDb,
  secret: Secret,
): Promise<SealedDb<Schema>> {
  checkSecret(secret);
  const keys = await deriveKeys(secret);
  const hashed = async (name: string) =>
    base64url(new Uint8Array(await crypto.subtle.sign("HMAC", keys.names, utf8(name)), 0, 16));
  const check: Change = {
    collection: CHECK_COLLECTION,
    id: CHECK_ID,
    record: recordText([
      {
        name: "mac",
        stamp: NAME_STAMP,
        json: JSON.stringify(await hashed("starlingdb key check")),
      },
    ]),
  };
  /** Maps each mirror ID this device has worked out to the record it stands for. Needed because a deletion names no record. */
  const names = new Map<string, { collection: string; id: string }>();

  async function mirrorId(collection: string, id: string): Promise<string> {
    const hid = await hashed(`${collection}/${id}`);
    names.set(hid, { collection, id });
    return hid;
  }

  async function sealField(
    hid: string,
    name: string,
    stamp: string,
    text: string,
  ): Promise<RecordField> {
    const additionalData = utf8(`${hid}\n${name}\n${stamp}`);
    const payload = utf8(text);
    const nonceInput = new Uint8Array(additionalData.length + 1 + payload.length);
    nonceInput.set(additionalData);
    nonceInput.set(payload, additionalData.length + 1);
    const iv = new Uint8Array(await crypto.subtle.sign("HMAC", keys.nonces, nonceInput), 0, 12);
    const box = await crypto.subtle.encrypt(
      { name: "AES-GCM", iv, additionalData },
      keys.records,
      payload,
    );
    const sealedBytes = new Uint8Array(12 + box.byteLength);
    sealedBytes.set(iv);
    sealedBytes.set(new Uint8Array(box), 12);
    return { name, stamp, json: JSON.stringify(base64(sealedBytes)) };
  }

  async function openField(hid: string, { name, stamp, json }: RecordField): Promise<string> {
    const sealedBytes = unbase64(JSON.parse(json));
    let opened: ArrayBuffer;
    try {
      opened = await crypto.subtle.decrypt(
        {
          name: "AES-GCM",
          iv: sealedBytes.subarray(0, 12),
          additionalData: utf8(`${hid}\n${name}\n${stamp}`),
        },
        keys.records,
        sealedBytes.subarray(12),
      );
    } catch (error) {
      throw dbError(
        "secret",
        `mirror record ${hid} is sealed with another secret than this database's, or was changed`,
        error,
      );
    }
    return new TextDecoder().decode(opened);
  }

  async function seal({ collection, id, record }: Change): Promise<Change> {
    const hid = await mirrorId(collection, id);
    const fields = recordFields(record);
    if (!fields) return { collection: SEALED, id: hid, record: DELETED };
    const sealedFields = [await sealField(hid, NAME, NAME_STAMP, `${collection}/${id}`)];
    for (const { name, stamp, json } of fields) {
      // A field name holds no whitespace, so the first space ends it.
      sealedFields.push(
        await sealField(hid, await hashed(`${collection}/${id}/${name}`), stamp, `${name} ${json}`),
      );
    }
    return { collection: SEALED, id: hid, record: recordText(sealedFields) };
  }

  /** Returns the app record that a mirror record stands for. `undefined` for a deletion of a record this device has never held. */
  async function unseal({ id: hid, record }: Change): Promise<Change | undefined> {
    const sealedFields = recordFields(record);
    if (!sealedFields) {
      const name = names.get(hid);
      return name && { ...name, record: DELETED };
    }
    const nameField = sealedFields.find((field) => field.name === NAME);
    if (!nameField) {
      throw dbError("damaged", `mirror record ${hid} does not say which record it seals`);
    }
    const name = await openField(hid, nameField);
    // Neither a collection nor an ID holds a slash.
    const [collection, id] = [name.slice(0, name.indexOf("/")), name.slice(name.indexOf("/") + 1)];
    if ((await mirrorId(collection, id)) !== hid)
      throw dbError("damaged", `mirror record ${hid} does not match what it seals`);
    const fields: RecordField[] = [];
    for (const field of sealedFields) {
      if (field === nameField) continue;
      const text = await openField(hid, field);
      const [fieldName, json] = [
        text.slice(0, text.indexOf(" ")),
        text.slice(text.indexOf(" ") + 1),
      ];
      if ((await hashed(`${collection}/${id}/${fieldName}`)) !== field.name) {
        throw dbError("damaged", `mirror record ${hid} does not match what it seals`);
      }
      fields.push({ name: fieldName, stamp: field.stamp, json });
    }
    return { collection, id, record: recordText(fields) };
  }

  async function sealAll(written: { collection: string; id: string }[]) {
    const changes: Change[] = [];
    for (const { collection, id } of written) {
      const change = await app.change(collection, id);
      if (change) changes.push(await seal(change));
    }
    if (changes.length) await mirror.merge(changes);
  }

  async function unsealAll(mirrored: Change[]): Promise<Changed[]> {
    const opened: Change[] = [];
    const unknown: string[] = [];
    for (const change of mirrored) {
      const record = await unseal(change);
      if (record) opened.push(record);
      else unknown.push(change.id);
    }
    // A deletion names only its mirror ID. If the app holds that record, we find it by working out
    // the mirror ID of every app record. If the app does not hold it, there is nothing to delete.
    if (unknown.length) {
      for (const { collection, id } of await app.changes()) await mirrorId(collection, id);
      for (const hid of unknown) {
        const name = names.get(hid);
        if (name) opened.push({ ...name, record: DELETED });
      }
    }
    return opened.length ? app.merge(opened) : [];
  }

  // A mirror holds the key check of the secret it was first opened with.
  const held = await mirror.change(CHECK_COLLECTION, CHECK_ID);
  if (held && held.record !== check.record) {
    throw dbError("secret", "this database was sealed with another secret: open it with that one");
  }
  if (!held) await mirror.merge([check]);

  // Brings the two databases into agreement. Where a record's stamps differ, each database gives
  // its version to the other, and both merges keep the later fields. This way the rule for which
  // version wins lives only in the merge.
  const inMirror = new Map(
    (await mirror.changes()).filter((c) => c.collection === SEALED).map((c) => [c.id, c]),
  );
  const toSeal: Change[] = [];
  const toOpen: Change[] = [];
  for (const change of await app.changes()) {
    const hid = await mirrorId(change.collection, change.id);
    const theirs = inMirror.get(hid);
    inMirror.delete(hid);
    if (theirs && stampsOf(theirs.record) === stampsOf(change.record)) continue;
    toSeal.push(change);
    if (theirs) toOpen.push(theirs);
  }
  if (toSeal.length) await mirror.merge(await Promise.all(toSeal.map(seal)));
  await unsealAll([...toOpen, ...inMirror.values()]);

  function noting(tx: Tx<Schema>, written: { collection: string; id: string }[]): Tx<Schema> {
    return new Proxy(tx, {
      get(target, property) {
        const value = Reflect.get(target, property);
        if (typeof value !== "function") return value;
        if (property === "insert" || property === "update" || property === "delete") {
          return (collection: string, id: string, ...rest: unknown[]) => {
            written.push({ collection, id });
            return value.call(target, collection, id, ...rest);
          };
        }
        return value.bind(target);
      },
    });
  }

  const { answerSync: _a, askSync: _b, finishSync: _c, ...reads } = app;
  return {
    ...reads,
    insert: async (collection, id, values) => {
      await app.insert(collection, id, values);
      await sealAll([{ collection, id }]);
    },
    update: async (collection, id, values) => {
      await app.update(collection, id, values);
      await sealAll([{ collection, id }]);
    },
    delete: async (collection, id) => {
      await app.delete(collection, id);
      await sealAll([{ collection, id }]);
    },
    write: async (writes) => {
      await app.write(writes);
      await sealAll(writes);
    },
    transaction: async (run) => {
      const written: { collection: string; id: string }[] = [];
      const result = await app.transaction((tx) => run(noting(tx, written)));
      await sealAll(written);
      return result;
    },
    merge: async (changes) => {
      const changed = await app.merge(changes);
      await sealAll(changed);
      return changed;
    },
    sync: async (exchange) => {
      // The first request of a sync sends no records, so it also asks for the server's key check.
      // If that was sealed with another secret, the sync stops before this device sends anything.
      let first = true;
      const checked = async (request: SyncRequest) => {
        if (!first) return exchange(request);
        first = false;
        const reply = await exchange({ ...request, keys: [...(request.keys ?? []), CHECK_KEY] });
        const theirs = reply.changes?.find(
          (change) => change.collection === CHECK_COLLECTION && change.id === CHECK_ID,
        );
        if (theirs && theirs.record !== check.record) {
          throw dbError(
            "secret",
            "the server's records are sealed with another secret than this database's, so this device sent nothing: open it with the user's secret",
          );
        }
        return reply;
      };
      const { changed, same } = await mirror.sync(checked);
      const mirrored: Change[] = [];
      for (const { collection, id } of changed) {
        const change = collection === SEALED ? await mirror.change(SEALED, id) : undefined;
        if (change) mirrored.push(change);
      }
      return { changed: await unsealAll(mirrored), same };
    },
    close: async () => {
      await app.close();
      await mirror.close();
    },
  };
}

/**
 * Lists the stamps of a record's fields, sorted, regardless of which field holds each stamp.
 * Returns `deleted` for a deleted record.
 * A write stamps the fields it sets with a stamp that no other write has. So two versions of a
 * record with the same stamps are the same version.
 * The field that a mirror record adds is left out, so a record and its mirror record compare equal
 * when they agree.
 */
function stampsOf(record: string): string {
  const fields = recordFields(record);
  if (!fields) return DELETED;
  const stamps = fields
    .filter((field) => field.name !== NAME || field.stamp !== NAME_STAMP)
    .map((field) => field.stamp);
  return stamps.sort().join(" ");
}

async function deriveKeys(secret: Secret) {
  const base = ArrayBuffer.isView(secret) ? await importSecret(secret) : secret;
  const derive = (
    info: string,
    algorithm: AesKeyGenParams | HmacImportParams,
    usages: KeyUsage[],
  ) =>
    crypto.subtle.deriveKey(
      { name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: utf8(info) },
      base,
      algorithm,
      false,
      usages,
    );
  return {
    records: await derive("starlingdb sealed records", { name: "AES-GCM", length: 256 }, [
      "encrypt",
      "decrypt",
    ]),
    names: await derive("starlingdb sealed names", { name: "HMAC", hash: "SHA-256", length: 256 }, [
      "sign",
    ]),
    nonces: await derive(
      "starlingdb sealed nonces",
      { name: "HMAC", hash: "SHA-256", length: 256 },
      ["sign"],
    ),
  };
}

const utf8 = (text: string) => new TextEncoder().encode(text);

function base64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 0x8000)
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(binary);
}

function base64url(bytes: Uint8Array): string {
  return base64(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function unbase64(text: string): Uint8Array<ArrayBuffer> {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}
