// node --experimental-strip-types --test src/air.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { BANDS, hang, hash } from "./air.ts";

test("the bands follow one another without a gap", () => {
  for (let i = 1; i < BANDS.length; i++) assert.equal(BANDS[i][0], BANDS[i - 1][1]);
});

test("no name covers another, and no line crosses a name", () => {
  let hung = 0;
  for (let round = 0; round < 300; round++) {
    const names = Array.from({ length: 6 }, (_, i) => ({ x: 1200 * hash(round, i), w: 60 + 120 * hash(round, i + 50) }));
    const taken = { l: 700, r: 860, rows: 1 };
    const placed = hang(names, 1200, 5, taken);
    if (!placed) continue;
    hung++;
    assert.equal(placed.length, names.length);
    for (const a of placed) {
      assert.ok(a.r <= 1200 && a.row < 5);
      assert.ok(a.row >= taken.rows || a.r <= taken.l || a.l >= taken.r, "clear of the chin");
      for (const b of placed) {
        if (a === b) continue;
        if (a.row === b.row) assert.ok(a.r <= b.l || b.r <= a.l, "side by side");
        // the line of a goes down to its row, past the names in the rows above
        if (b.row < a.row) assert.ok(a.x < b.l || a.x > b.r, "no line across a name");
      }
    }
  }
  assert.ok(hung > 100);
});

test("names that don't fit are refused", () => {
  assert.equal(hang([{ x: 10, w: 100 }, { x: 20, w: 100 }], 400, 1), null);
});
