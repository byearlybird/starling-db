// Checks the types of each entry. Nothing here runs. The file passes when the type checker finds no
// error. Each `@ts-expect-error` line marks code the compiler must refuse.
import { memoryFile, openMemory, sync } from "../src/index";
import { open as openOnDisk, openFile } from "../src/node";
import { open as openInBrowser } from "../src/web";
import type { Db, Json, Order, Scalar, ScalarField, SyncRequest, Untyped } from "../src/index";

type Todo = { title: string; done: boolean };
type Schema = { todos: Todo };

declare const phone: Db<Schema>;
declare const server: Db<Schema>;
const exchange = async (request: SyncRequest) => server.answerSync(request);
const same: Promise<boolean> = sync(phone, exchange, {
  onChange: (changed) => void changed.map(({ collection, id }) => `${collection}/${id}`),
}).then((synced) => synced.same);
// An exchange may also answer at once.
void sync(phone, (request) => server.answerSync(request));
// @ts-expect-error the exchange resolves to a reply
void sync(phone, async () => ({}));

const inBrowser: Promise<Db<Schema>> = openInBrowser<Schema>("app.starling", { device: "laptop" });
const onDisk: Db<Schema> = openOnDisk<Schema>("/data/app.starling", { device: "server" });
const inOwnFile: Db<Schema> = openFile<Schema>(memoryFile(), { device: "server" });
void openMemory<Schema>({ device: "test", bytes: new Uint8Array(0) });
// @ts-expect-error a path is for `open`
void openFile<Schema>("/data/app.starling");
// @ts-expect-error the device name goes in the options
void openInBrowser<Schema>("app.starling", "laptop");

// @ts-expect-error a Date would be stored as a string, and read back as one
void openMemory<{ events: { at: Date } }>();
// @ts-expect-error a Set would be stored as {}
void openMemory<{ todos: { tags: Set<string> } }>();
// @ts-expect-error at any depth
void openMemory<{ todos: { meta: { byId: Map<string, number> } } }>();
interface Note {
  body: string;
  tags: readonly string[];
  meta?: { pinned: boolean | null };
  extra: unknown;
}
void openMemory<{ notes: Note }>();

// The types an app needs to name what it passes and gets.
export type Named = [Json, Order<Todo>, Scalar, ScalarField<Todo>, Untyped];
export { same, inBrowser, onDisk, inOwnFile };
