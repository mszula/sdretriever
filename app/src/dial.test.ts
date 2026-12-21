// node --experimental-strip-types --test src/dial.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { CUT, axisOf, columnBins, flagsOf, hzAt, spanOf, ticksOf, withOutliers, xOf } from "./dial.ts";

const near = (a: number, b: number, tol: number) => assert.ok(Math.abs(a - b) <= tol, `${a} is not within ${tol} of ${b}`);

test("a frequency and its place on the dial agree both ways", () => {
  const ax = axisOf([{ lo: 87e6, hi: 108.5e6, weight: 2 }, { lo: 174e6, hi: 240e6 }], 1000);
  for (const hz of [87e6, 95.3e6, 108.5e6, 174e6, 223.936e6, 240e6]) near(hzAt(ax, xOf(ax, hz)!), hz, 1);
  assert.equal(xOf(ax, 150e6), null);
  near(ax.parts[1].x0 - ax.parts[0].x1, CUT, 1e-9);
  near(ax.parts[1].x1, 1000, 1e-6);
});

test("a range is cut to what the dial shows", () => {
  const ax = axisOf([{ lo: 100e6, hi: 200e6 }], 500);
  assert.deepEqual(spanOf(ax, 50e6, 400e6), [0, 500]);
  assert.equal(spanOf(ax, 300e6, 400e6), null);
});

test("every bin the dial shows is under some column, and none in a cut", () => {
  const grid = { startHz: 90e6, binHz: 100e3, bins: 1000 };
  const ax = axisOf([{ lo: 95e6, hi: 105e6 }, { lo: 150e6, hi: 170e6 }], 600);
  const cols = columnBins(grid, ax);
  const seen = new Set<number>();
  for (let x = 0; x < ax.width; x++) {
    for (let i = cols[2 * x]; i < cols[2 * x + 1]; i++) seen.add(i);
    if (x > ax.parts[0].x1 && x < ax.parts[1].x0 - 1) assert.equal(cols[2 * x], cols[2 * x + 1]);
  }
  for (let i = 51; i < 149; i++) assert.ok(seen.has(i), `bin ${i}`);
  // the second piece is mostly beyond the grid (which ends at 190 MHz), but not past its end
  assert.ok(Math.max(...seen) < grid.bins);
});

test("the numbers under the dial don't run into each other", () => {
  for (const [lo, hi] of [[24, 6000], [87, 108.5], [433, 435], [2395, 2500], [104.4, 104.6], [174, 240]])
    for (const width of [160, 328, 700, 1240]) {
      const ticks = ticksOf(axisOf([{ lo: lo * 1e6, hi: hi * 1e6 }], width).parts[0]).filter((t) => t.mhz !== undefined);
      assert.ok(ticks.length >= 1, `${lo}–${hi} at ${width} px has no number`);
      for (let i = 1; i < ticks.length; i++) assert.ok(ticks[i].x - ticks[i - 1].x >= 40, `${lo}–${hi} at ${width} px`);
    }
});

test("a number is as exact as its step", () => {
  const ticks = ticksOf(axisOf([{ lo: 104.4e6, hi: 104.6e6 }], 700).parts[0]).filter((t) => t.mhz !== undefined);
  for (const t of ticks) near(Number(t.mhz!.toFixed(t.digits)), t.mhz!, 1e-9);
});

test("names never overlap, and their lines never cross another name", () => {
  const names = Array.from({ length: 40 }, (_, i) => ({ id: String(i), text: "", x: (i * 137) % 900, w: 40 + ((i * 53) % 60) }));
  const flags = flagsOf(names, 900, 3);
  assert.ok(flags.length > 8);
  const box = (f: (typeof flags)[0]) => (f.flip ? [f.x - f.w, f.x] : [f.x, f.x + f.w]);
  for (const a of flags)
    for (const b of flags) {
      if (a === b) continue;
      const [a0, a1] = box(a);
      const [b0, b1] = box(b);
      if (a.row === b.row) assert.ok(a1 <= b0 || b1 <= a0, "two names share a place");
      // the line of `a` passes the rows under its own
      if (b.row < a.row) assert.ok(a.x <= b0 || a.x >= b1, "a line crosses a name");
    }
});

test("the first name given is the last to be dropped", () => {
  const flags = flagsOf([{ id: "first", text: "", x: 50, w: 80 }, { id: "second", text: "", x: 52, w: 80 }], 400, 1);
  assert.deepEqual(flags.map((f) => f.id), ["first"]);
});

test("a page's dial grows a piece for what lies outside its bands", () => {
  const bands = [{ lo: 108e6, hi: 137e6 }, { lo: 1085e6, hi: 1095e6 }];
  assert.deepEqual(withOutliers(bands, [120e6, 1090e6]), bands);
  const out = withOutliers(bands, [403e6]);
  assert.equal(out.length, 3);
  assert.ok(out[1].lo < 403e6 && out[1].hi > 403e6);
  // just past the edge: the band stretches instead
  const wider = withOutliers(bands, [138e6]);
  assert.equal(wider.length, 2);
  assert.ok(wider[0].hi > 138e6);
  assert.deepEqual(withOutliers(withOutliers(bands, [138e6]), [138e6]), wider);
});
