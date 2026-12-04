// End-to-end encrypted sync: a device syncs through a server that holds its records sealed, so
// whoever runs the server cannot read them. The server is the same `answerSync` as ever and needs
// no key: a merge reads only a record's first line, its stamp, and keeps the winner whole.
//
//   const secret = generateSecret();          // 32 bytes, shared by the user's devices, never sent
//   const db = await sealed(await open<Schema>("app.starling", "laptop"),
//                           await open("app.sealed", "laptop"), secret);
//   await db.insert("todos", "t1", { title: "Buy milk", done: false });
//   await db.sync(exchange);                   // exchange as for `SharedDb.sync`
//
// A device keeps two databases. The app's holds the records in plain text, so queries work as
// ever. The mirror holds the same records sealed, and it is the one that syncs: a tree's hashes
// cover what it holds, so the copy a server compares with must hold exactly what the server does.
//
// In the mirror every record is in one collection, `sealed`, under an ID that is a keyed hash of
// its collection and ID, so the server learns neither. A live record keeps its stamp and holds one
// field, `sealed`: AES-GCM of its collection, ID and whole text, bound to its mirror ID and stamp.
// A deleted record is `deleted` there too, as a merge must see it to let it win.
//
// The server still sees how many records there are, their sizes, which are deleted, each one's
// stamp (how many times it was written, and the name of the device that wrote it last) and when
// they change. Name devices with something that says nothing, such as a random ID.
//
// Writes through the returned database are sealed into the mirror once they commit. One that
// commits but is not sealed, as when a tab closes between the two, is sealed the next time the
// pair is opened, when `sealed` compares every record of the two.
import type { SharedDb, Synced, SyncReply, SyncRequest } from "./index.js";
import type { Change, Changed, Collections, Tx, Untyped } from "./starlingdb.js";

/** The one collection of the mirror. */
const SEALED = "sealed";
const DELETED = "deleted";

/** `SharedDb`, with `sync` syncing the sealed mirror. The steps of a sync are left out, as they would skip the sealing. */
export type SealedDb<Schema extends Collections<Schema> = Untyped> = Omit<
  SharedDb<Schema>,
  "answerSync" | "askSync" | "finishSync"
> & {
  /** Syncs the mirror with the server's copy, then merges what it brought into the app's database. Returns what changed there. */
  sync(exchange: (request: SyncRequest) => Promise<SyncReply>): Promise<Synced>;
};

/** A new secret for `sealed`: 32 random bytes, to share between a user's devices and keep from the server. */
export function generateSecret(): Uint8Array {
  return crypto.getRandomValues(new Uint8Array(32));
}

/**
 * `app` with its records synced sealed, through `mirror`. Both are this device's, opened with the
 * same device name; `secret` is the same on all of the user's devices. Resolves once every record
 * of the two agrees.
 */
export async function sealed<Schema extends Collections<Schema> = Untyped>(
  app: SharedDb<Schema>,
  mirror: SharedDb,
  secret: Uint8Array,
): Promise<SealedDb<Schema>> {
  if (secret.length !== 32) throw new Error("a secret is 32 bytes: see generateSecret");
  const keys = await deriveKeys(secret);
  /** Each mirror ID this device has worked out, to the record it stands for: a deletion names no record. */
  const names = new Map<string, { collection: string; id: string }>();

  async function mirrorId(collection: string, id: string): Promise<string> {
    const tag = await crypto.subtle.sign("HMAC", keys.names, utf8(`${collection}/${id}`));
    const hid = base64url(new Uint8Array(tag, 0, 16));
    names.set(hid, { collection, id });
    return hid;
  }

  async function seal({ collection, id, record }: Change): Promise<Change> {
    const hid = await mirrorId(collection, id);
    if (record === DELETED) return { collection: SEALED, id: hid, record };
    const stamp = head(record);
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const payload = utf8(JSON.stringify({ collection, id, record }));
    const box = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: utf8(`${hid}\n${stamp}`) }, keys.records, payload);
    const sealedBytes = new Uint8Array(12 + box.byteLength);
    sealedBytes.set(iv);
    sealedBytes.set(new Uint8Array(box), 12);
    return { collection: SEALED, id: hid, record: `${stamp}\nsealed ${JSON.stringify(base64(sealedBytes))}` };
  }

  /** The app's record a mirror record stands for; `undefined` for a deletion of one this device has never held. */
  async function unseal({ id: hid, record }: Change): Promise<Change | undefined> {
    if (record === DELETED) {
      const name = names.get(hid);
      return name && { ...name, record };
    }
    const stamp = head(record);
    const line = record.slice(stamp.length + 1);
    if (!line.startsWith("sealed ")) throw new Error(`mirror record ${hid} is not sealed`);
    const sealedBytes = unbase64(JSON.parse(line.slice("sealed ".length)));
    const opened = await crypto.subtle.decrypt(
      { name: "AES-GCM", iv: sealedBytes.subarray(0, 12), additionalData: utf8(`${hid}\n${stamp}`) },
      keys.records,
      sealedBytes.subarray(12),
    );
    const change: Change = JSON.parse(new TextDecoder().decode(opened));
    if (head(change.record) !== stamp || (await mirrorId(change.collection, change.id)) !== hid) {
      throw new Error(`mirror record ${hid} does not match what it seals`);
    }
    return change;
  }

  /** Seals the app's current version of each record into the mirror. */
  async function sealAll(written: { collection: string; id: string }[]) {
    const changes: Change[] = [];
    for (const { collection, id } of written) {
      const change = await app.change(collection, id);
      if (change) changes.push(await seal(change));
    }
    if (changes.length) await mirror.merge(changes);
  }

  /** Merges mirror records into the app's database, and returns what changed there. */
  async function unsealAll(mirrored: Change[]): Promise<Changed[]> {
    const opened: Change[] = [];
    const unknown: string[] = [];
    for (const change of mirrored) {
      const record = await unseal(change);
      if (record) opened.push(record);
      else unknown.push(change.id);
    }
    // A deletion names only its mirror ID. If the app holds that record, it is found by working
    // out the mirror ID of every record there; if not, there is nothing for it to delete.
    if (unknown.length) {
      for (const { collection, id } of await app.changes()) await mirrorId(collection, id);
      for (const hid of unknown) {
        const name = names.get(hid);
        if (name) opened.push({ ...name, record: DELETED });
      }
    }
    return opened.length ? app.merge(opened) : [];
  }

  // Brings the two into agreement. Where a record's stamps differ, each gives its version to the
  // other and both merges keep the later one, so the rule for which wins lives only in the merge.
  const inMirror = new Map((await mirror.changes()).filter((c) => c.collection === SEALED).map((c) => [c.id, c]));
  const toSeal: Change[] = [];
  const toOpen: Change[] = [];
  for (const change of await app.changes()) {
    const hid = await mirrorId(change.collection, change.id);
    const theirs = inMirror.get(hid);
    inMirror.delete(hid);
    if (theirs && head(theirs.record) === head(change.record)) continue;
    toSeal.push(change);
    if (theirs) toOpen.push(theirs);
  }
  if (toSeal.length) await mirror.merge(await Promise.all(toSeal.map(seal)));
  await unsealAll([...toOpen, ...inMirror.values()]);

  /** `tx`, noting the record each write names. */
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
      const { changed, same } = await mirror.sync(exchange);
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

/** A record's first line: its stamp, or `deleted`. */
function head(record: string): string {
  const end = record.indexOf("\n");
  return end === -1 ? record : record.slice(0, end);
}

async function deriveKeys(secret: Uint8Array) {
  const base = await crypto.subtle.importKey("raw", secret as Uint8Array<ArrayBuffer>, "HKDF", false, ["deriveKey"]);
  const derive = (info: string, algorithm: AesKeyGenParams | HmacImportParams, usages: KeyUsage[]) =>
    crypto.subtle.deriveKey({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: utf8(info) }, base, algorithm, false, usages);
  return {
    records: await derive("starlingdb sealed records", { name: "AES-GCM", length: 256 }, ["encrypt", "decrypt"]),
    names: await derive("starlingdb sealed names", { name: "HMAC", hash: "SHA-256", length: 256 }, ["sign"]),
  };
}

const utf8 = (text: string) => new TextEncoder().encode(text);

function base64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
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
