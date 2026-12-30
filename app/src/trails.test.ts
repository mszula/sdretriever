// node --experimental-strip-types --test src/trails.test.ts
// Meteors of a visit: hours counted by how long the radio listened, echoes taken back, copies joined.
import assert from "node:assert/strict";
import { test } from "node:test";

import { joinVisits, readCopy } from "./copy.ts";
import { addTrails, echoesIn, hoursShown, joinTrails, longer, rateOf, TRAILS_COLUMNS, TRAILS_ROWS, type TrailsHeard } from "./trails.ts";
import type { Visit } from "./visits.ts";

const HOUR = 3_600_000;
const T = 1_799_020_800_000; // the beginning of an hour
const HZ = 143.05e6;
const at = (s: number) => T + s * 1000;
const echo = (at_s: number, for_s = 0.2) => ({ at_s, for_s, hz: HZ + 20, db: 18 });

test("echoes by the hour, over the time the radio listened", () => {
  let t = addTrails(undefined, HZ, { echoes: [echo(100), echo(200, 3)], gone: [] }, 1200, at(1200), at);
  t = addTrails(t, HZ, { echoes: [echo(3700)], gone: [] }, 200, at(3800), at);
  assert.deepEqual(t.hours, [{ at: T, heard_s: 1200, echoes: 2, long: 1 }, { at: T + HOUR, heard_s: 200, echoes: 1, long: 0 }]);
  assert.deepEqual(t.hours.map(rateOf), [6, null]);
  assert.deepEqual(t.latest.map((e) => e.at), [at(3700), at(200), at(100)]);
  assert.equal(echoesIn(t), 3);
  // one hour alone is no chart
  assert.deepEqual(hoursShown(t), []);
});

test("what came by the clock is taken back", () => {
  const t = addTrails(undefined, HZ, { echoes: [echo(10), echo(20), echo(25, 2)], gone: [] }, 30, at(30), at);
  const now = addTrails(t, HZ, { echoes: [], gone: [10, 20] }, 1, at(31), at);
  assert.deepEqual([now.hours[0].echoes, now.hours[0].long, now.latest.length], [1, 1, 1]);
  // and nothing was changed in the old one
  assert.deepEqual([t.hours[0].echoes, t.latest.length], [3, 3]);
});

test("the chart keeps the hours without listening between those with it", () => {
  const hour = (n: number, echoes: number) => ({ at: T + n * HOUR, heard_s: 3600, echoes, long: 0 });
  const t: TrailsHeard = { hz: HZ, hours: [hour(0, 5), hour(3, 9)], latest: [] };
  assert.deepEqual(hoursShown(t).map((h) => h.hour?.echoes ?? null), [5, null, null, 9]);
  assert.equal(hoursShown({ ...t, hours: Array.from({ length: 40 }, (_, i) => hour(i, i)) }).length, 24);
});

test("a copy of the visits has them, unless they make no sense", () => {
  const visit = (trails: object, id = T) => ({ id, start: T, last: T, trails }) as unknown as Visit;
  const a = addTrails(undefined, HZ, { echoes: [echo(10)], gone: [] }, 600, at(600), at);
  const b = addTrails(a, HZ, { echoes: [echo(700)], gone: [] }, 600, at(1200), at);
  assert.deepEqual(joinTrails(a, b), b);
  assert.deepEqual(joinVisits(visit(b), visit(a)).trails, b);
  const { rows, unread } = readCopy(JSON.stringify({ format: "sdretriever-inventory/5", visits: [visit(b), visit({ hz: HZ, hours: [{ at: "?" }], latest: [] }, T + 1)] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("the strip holds a minute", () => {
  const piece = new Uint8Array(TRAILS_ROWS * 600).fill(1);
  const two = longer(piece, new Uint8Array(TRAILS_ROWS * 600).fill(2));
  assert.equal(two.length, TRAILS_ROWS * TRAILS_COLUMNS);
  assert.deepEqual([two[0], two.at(-1)], [1, 2]);
});
