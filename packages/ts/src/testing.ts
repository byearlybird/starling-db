// Checks a file against a model of one: random reads, writes and truncations, each done to the
// file and to plain bytes, which must then agree. For every kind of file `Db` can live in: a
// `SyncFile` of your own should pass it before a database is put in it.
//
//   import { checkFile } from "@starlingdb/core/testing";
//   checkFile(myFile(), { steps: 5000, span: 300 });
import type { SyncFile } from "./starlingdb.js";

function same(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, index) => byte === b[index]);
}

/**
 * Runs `steps` random steps on `file`, which must start empty, at offsets below `span` bytes, and
 * returns the bytes it must now hold. Throws at the first step where the file and the model differ.
 * The same `seed` gives the same steps.
 */
export function checkFile(file: SyncFile, { steps, span, seed = 1 }: { steps: number; span: number; seed?: number }): Uint8Array {
  const upTo = (limit: number) => {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    return Math.floor((seed / 2 ** 32) * limit);
  };
  const expect = (holds: boolean, step: number, what: string) => {
    if (!holds) throw new Error(`step ${step}: the file's ${what} differs from the model's`);
  };
  let model = new Uint8Array(0);
  const resize = (length: number) => {
    const next = new Uint8Array(length);
    next.set(model.subarray(0, length));
    model = next;
  };
  for (let step = 0; step < steps; step++) {
    const at = upTo(span);
    const action = upTo(10);
    if (action === 0) {
      const length = upTo(span);
      resize(length);
      file.truncate(length);
    } else if (action < 5) {
      const bytes = Uint8Array.from({ length: upTo(span) }, () => 1 + upTo(255));
      if (bytes.length > 0 && at + bytes.length > model.length) resize(at + bytes.length);
      if (bytes.length > 0) model.set(bytes, at);
      expect(file.write(bytes, { at }) === bytes.length, step, "count of bytes written");
    } else {
      const buffer = new Uint8Array(upTo(span)).fill(255);
      const expected = model.subarray(at, at + buffer.length);
      expect(file.read(buffer, { at }) === expected.length, step, "count of bytes read");
      expect(same(buffer.subarray(0, expected.length), expected), step, "bytes");
    }
    expect(file.getSize() === model.length, step, "size");
  }
  const whole = new Uint8Array(model.length + 1);
  expect(file.read(whole, { at: 0 }) === model.length && same(whole.subarray(0, model.length), model), steps, "whole");
  return model;
}
