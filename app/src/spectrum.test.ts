// node --experimental-strip-types --test src/spectrum.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { overlay, regrid, sameGrid } from "./spectrum.ts";

const row = (...v: number[]) => Float32Array.from(v);
const same = (a: Float32Array, b: number[]) => assert.deepEqual([...a].map((x) => (Number.isNaN(x) ? null : x)), b.map((x) => (Number.isNaN(x) ? null : x)));

test("a partial row keeps the rest of the band from before", () => {
  same(overlay(row(1, 2, 3, 4), row(NaN, 9, NaN, NaN), 0, 4), [1, 9, 3, 4]);
});

test("a live slice lands at its bins and nowhere past the row", () => {
  const base = row(1, 2, 3, 4);
  same(overlay(base, row(7, 8, 9), 2, 4), [1, 2, 7, 8]);
  same(overlay(base, row(7, 8), -1, 4), [8, 2, 3, 4]);
  same(base, [1, 2, 3, 4]); // the old row is left as it was
});

test("without a row before, only the slice is measured", () => {
  same(overlay(undefined, row(5), 1, 3), [NaN, 5, NaN]);
});

test("a coarser grid takes the strongest bin under each new bin", () => {
  const from = { startHz: 100e6, binHz: 25e3, bins: 8 };
  const to = { startHz: 100e6, binHz: 100e3, bins: 2 };
  same(regrid(row(1, 5, 2, 3, NaN, NaN, 4, NaN), from, to), [5, 4]);
});

test("a narrower range keeps its part, a wider one is empty beyond the old", () => {
  const from = { startHz: 100e6, binHz: 100e3, bins: 4 };
  same(regrid(row(1, 2, 3, 4), from, { startHz: 100.1e6, binHz: 100e3, bins: 2 }), [2, 3]);
  same(regrid(row(1, 2, 3, 4), from, { startHz: 99.9e6, binHz: 100e3, bins: 6 }), [NaN, 1, 2, 3, 4, NaN]);
  same(regrid(row(1, 2), { startHz: 100e6, binHz: 100e3, bins: 2 }, { startHz: 100e6, binHz: 50e3, bins: 4 }), [1, 1, 2, 2]);
});

test("the same grid is recognised", () => {
  assert.ok(sameGrid({ startHz: 1, binHz: 2, bins: 3 }, { startHz: 1, binHz: 2, bins: 3 }));
  assert.ok(!sameGrid({ startHz: 1, binHz: 2, bins: 3 }, { startHz: 1, binHz: 2, bins: 4 }));
});
