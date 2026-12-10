import assert from "node:assert/strict";
import { test } from "node:test";
import { EmitterIndex, nearest } from "./emitter-index.ts";
import type { Emitter } from "./inventory.ts";

const emitter = (id: number, lo: number, hi: number) => ({ id, freq: (lo + hi) / 2, freqLo: lo, freqHi: hi }) as Emitter;
const signal = (lo: number, hi: number) => ({ freq: (lo + hi) / 2, freq_lo: lo, freq_hi: hi });

test("finds what going through every emitter finds", () => {
  let seed = 7;
  const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const range = (): [number, number] => {
    const lo = 1e6 + rnd() * 300e6;
    return [lo, lo + (rnd() < 0.2 ? rnd() * 20e6 : rnd() * 400e3)];
  };
  const all = new Map(Array.from({ length: 400 }, (_, i) => [i, emitter(i, ...range())]));
  const index = new EmitterIndex(all);
  let found = 0;
  for (let i = 0; i < 1000; i++) {
    const s = signal(...range());
    const want = nearest(s, all.values());
    assert.equal(index.match(s)?.id, want?.id);
    if (want) found++;
  }
  assert.ok(found > 100 && found < 1000, `${found} of 1000`);
});

test("follows emitters that move, are replaced, or go", () => {
  const all = new Map([[1, emitter(1, 100e6, 100.1e6)]]);
  const index = new EmitterIndex(all);
  Object.assign(all.get(1)!, { freq: 105e6, freqLo: 104.9e6, freqHi: 105.1e6 });
  index.add(all.get(1)!);
  assert.equal(index.match(signal(104.95e6, 105.05e6))?.id, 1);
  assert.equal(index.match(signal(100e6, 100.1e6)), undefined, "not where it was");
  all.set(1, { ...all.get(1)!, label: "renamed" });
  assert.equal(index.match(signal(104.95e6, 105.05e6))?.label, "renamed");
  all.delete(1);
  assert.equal(index.match(signal(104.95e6, 105.05e6)), undefined);
});
