import type { SyncFile } from "./starling-db.js";

function same(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, index) => byte === b[index]);
}

/**
 * Runs `steps` random reads and writes on `file`, each of fewer than `span` bytes. `file` must start
 * empty.
 * Returns the bytes the file must now hold.
 * Throws at the first step where the file and the model differ.
 * The same `seed` gives the same steps.
 */
export function checkFile(
  file: SyncFile,
  { steps, span, seed = 1 }: { steps: number; span: number; seed?: number },
): Uint8Array {
  const upTo = (limit: number) => {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    return Math.floor((seed / 2 ** 32) * limit);
  };
  const expect = (holds: boolean, step: number, what: string) => {
    if (!holds) throw new Error(`step ${step}: the file's ${what} differs from the model's`);
  };
  let model = new Uint8Array(0);
  for (let step = 0; step < steps; step++) {
    // Up to `span` past the end, so that some writes leave a gap and some reads find nothing.
    const at = upTo(model.length + span);
    if (upTo(2) === 0) {
      // Bytes are never zero, so a write that lands in the wrong place can't pass for the zeros of a gap.
      const bytes = Uint8Array.from({ length: upTo(span) }, () => 1 + upTo(255));
      if (bytes.length > 0) {
        const next = new Uint8Array(Math.max(model.length, at + bytes.length));
        next.set(model);
        next.set(bytes, at);
        model = next;
      }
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
  expect(
    file.read(whole, { at: 0 }) === model.length && same(whole.subarray(0, model.length), model),
    steps,
    "whole",
  );
  return model;
}
