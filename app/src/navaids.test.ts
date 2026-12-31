import test from "node:test";
import assert from "node:assert/strict";
import { inNavaidBand, localizerOf } from "./navaids.ts";

test("a glide path leads to its localizer", () => {
  assert.equal(localizerOf(332.0e6), 109.3e6);
  assert.equal(localizerOf(331.852e6), 109.35e6);
  assert.equal(localizerOf(335.0e6), 110.3e6);
  assert.equal(localizerOf(330.95e6), 111.95e6);
  assert.equal(localizerOf(332.2e6), null);
});

test("every channel of a glide path belongs to one localizer", () => {
  const all = Array.from({ length: 129 }, (_, i) => localizerOf(328.9e6 + i * 50e3)).filter((hz) => hz !== null);
  assert.equal(all.length, 40);
  assert.equal(new Set(all).size, 40);
  assert.ok(all.every((hz) => hz >= 108.1e6 && hz <= 111.95e6 && Math.floor(hz / 100e3) % 2 === 1));
});

test("the beacons' bands", () => {
  assert.ok([113.7e6, 332e6, 75e6, 375e3].every(inNavaidBand));
  assert.ok(![98e6, 336e6, 76e6, 1e6].some(inNavaidBand));
});
