// node --experimental-strip-types --test src/sweep-bottom.test.ts
// What is left of the lowest bins of a sweep from 0 Hz, in rows as an FFT with a Hann window makes them: noise, and lines
// of a given level over it. With the made-up radio in hackrf-pro.test.ts.
import assert from "node:assert/strict";
import { test } from "node:test";

import { SweepBottom } from "./radio/sweep-bottom.ts";
import { noise } from "./testing/fake-usb.ts";

/** How often each of the first bins is left in, after a while. `lines`: at how many bins from 0 Hz, how many dB over the
 *  noise. */
function kept(minHz: number, binHz: number, lines: [number, number][]): number[] {
  const bottom = new SweepBottom(minHz, binHz);
  const left = new Array<number>(20).fill(0);
  const rows = 400;
  for (let n = -20; n < rows; n++) {
    const row = Float32Array.from(left, (_, i) => {
      let [re, im] = [0, 1].map((part) => noise(1000 + (n + 20) * 40 + 2 * i + part) * Math.SQRT1_2);
      lines.forEach(([at, db], k) => {
        const x = i + 0.5 - at;
        const hann = Math.abs(x) < 1e-6 ? 1 : Math.sin(Math.PI * x) / (Math.PI * x * (1 - x * x));
        const phase = n * (k + 1);
        re += 10 ** (db / 20) * hann * Math.cos(phase);
        im += 10 ** (db / 20) * hann * Math.sin(phase);
      });
      return 10 * Math.log10(re * re + im * im);
    });
    bottom.clear(row);
    if (n >= 0) row.forEach((v, i) => Number.isNaN(v) || left[i]++);
  }
  return left.map((n) => n / rows);
}

test("a quiet band: what is in the range stays", () => {
  for (const binHz of [25e3, 100e3, 500e3]) {
    const under = Math.max(1, Math.round(100e3 / binHz));
    const share = kept(100e3, binHz, []);
    assert.ok(share.slice(0, under).every((s) => s === 0));
    assert.ok(share.slice(under).every((s) => s > 0.97), `${binHz}: ${share}`);
  }
});

test("a line below the range takes the bins it reaches with it, and no more", () => {
  // at 0 Hz and right under the range, weak and strong
  for (const [db, reach] of [[15, 3], [40, 6], [70, 15]]) {
    for (const at of [0, 0.9]) {
      const share = kept(100e3, 100e3, [[at, db]]);
      const first = share.findIndex((s) => s > 0.5);
      assert.ok(first > 1 && first <= reach, `${db} dB at ${at}: from bin ${first}`);
      assert.ok(share.slice(reach).every((s) => s > 0.97), `${share}`);
    }
  }
});

test("a station the line does not explain stays", () => {
  const share = kept(100e3, 25e3, [[0, 50], [9.3, 25]]);
  assert.deepEqual([share[8], share[9]].map((s) => s > 0.97), [true, true], `${share}`);
});
