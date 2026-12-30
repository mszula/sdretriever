// node --experimental-strip-types --test src/recent.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { Recent } from "./radio/recent.ts";

const at = { fs: 1000, centerHz: 100e6 };
/** Bytes from..to of a stream that counts. */
const count = (from: number, to: number) => Uint8Array.from({ length: to - from }, (_, i) => (from + i) % 251);

test("the last samples come back in order, however the stream was cut", () => {
  for (const piece of [2, 14, 62, 98, 100, 102, 350]) {
    const r = new Recent(at, 100);
    for (let k = 0; k < 1000; k += piece) {
      r.push(count(k, k + piece));
      const end = k + piece;
      assert.deepEqual(r.last(), count(Math.max(0, end - 100), end), `${piece} at ${k}`);
      assert.deepEqual(r.last(31), count(Math.max(0, end - 30), end), `${piece} at ${k}, 30 of them`);
    }
  }
});

test("twenty seconds at most, and nothing from before a break", () => {
  const r = new Recent(at);
  r.push(count(0, 50_000));
  assert.equal(r.last().length, 2 * 20 * at.fs);
  r.clear();
  assert.equal(r.last().length, 0);
  r.push(count(0, 10));
  assert.deepEqual(r.last(), count(0, 10));
});
