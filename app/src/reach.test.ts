// node --experimental-strip-types --test src/reach.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { reach } from "./reach.ts";

// a made-up place on the equator, where a degree of longitude is as long as one of latitude
const HOME = { lat: 0, lon: 0 };
const plane = (lat: number | null, lon: number | null, trail: [number, number, number][] = []) => ({ lat, lon, trail });

test("the farthest place in each direction, from positions and trails", () => {
  const r = reach(
    [
      plane(0.5, 0, [[1, 0, 3]]), // north: its trail went farther than where it is now
      plane(0, 1), // east
      plane(-0.3, -0.3), // southwest
      plane(null, null), // no position
    ],
    HOME,
  );
  assert.equal(r.aircraft, 3);
  assert.equal(Math.round(r.sectors[0]), 110_540);
  assert.equal(Math.round(r.sectors[9]), 111_320);
  assert.ok(r.sectors[22] > 45_000 && r.sectors[22] < 48_000, String(r.sectors[22]));
  assert.equal(r.sectors.filter((m) => m > 0).length, 3);
  assert.equal(Math.round(r.farthest!.deg), 90);
});

test("a position beyond any aircraft's horizon is a bad decode, not reach", () => {
  const r = reach([plane(10, 0), plane(0, -2)], HOME);
  assert.equal(r.aircraft, 1);
  assert.equal(r.sectors[0], 0);
  assert.equal(Math.round(r.farthest!.deg), 270);
});

test("nothing placed, no reach", () => {
  const r = reach([plane(null, null)], HOME);
  assert.equal(r.farthest, null);
  assert.equal(r.aircraft, 0);
});
