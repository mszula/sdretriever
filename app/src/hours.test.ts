// node --experimental-strip-types --test src/hours.test.ts
// When things are on the air: looks counted by the hour, shares of them, and two visits compared.
import assert from "node:assert/strict";
import { test } from "node:test";

import { compare } from "./compare.ts";
import { joinEmitters, joinVisits, readCopy } from "./copy.ts";
import { addHeard, addLook, HOUR_MS, hoursOf, joinHours, joinLooks, KEEP_HOURS, rhythmOf, sharesOf, type HeardHours, type Looks } from "./hours.ts";
import type { Emitter } from "./inventory.ts";
import type { Visit } from "./visits.ts";

const T = 1_799_020_800_000; // the beginning of an hour
const MHZ = 1e6;

test("looks by the hour and by the part of the band", () => {
  let looks: Looks[] | undefined;
  for (let s = 0; s < 3600; s += 10) looks = addLook(looks, T + s * 1000, 1 * MHZ, 6000 * MHZ);
  for (let s = 0; s < 100; s += 10) looks = addLook(looks, T + HOUR_MS + s * 1000, 24 * MHZ, 1766 * MHZ);
  assert.deepEqual(looks, [{ at: T, lo: 1 * MHZ, hi: 6000 * MHZ, n: 360 }, { at: T + HOUR_MS, lo: 24 * MHZ, hi: 1766 * MHZ, n: 10 }]);
});

test("a week is kept, not more", () => {
  let looks: Looks[] | undefined;
  let heard: HeardHours | undefined;
  for (let h = 0; h < KEEP_HOURS + 30; h++) {
    looks = addLook(looks, T + h * HOUR_MS, 1, 2);
    looks = addLook(looks, T + h * HOUR_MS, 3, 4);
    heard = addHeard(heard, T + h * HOUR_MS);
  }
  assert.deepEqual([looks!.length, looks![0].at], [2 * KEEP_HOURS, T + 30 * HOUR_MS]);
  assert.deepEqual([heard!.length, heard![0][0]], [KEEP_HOURS, T + 30 * HOUR_MS]);
});

test("silence is told from nobody listening", () => {
  const looks: Looks[] = [
    { at: T, lo: 1 * MHZ, hi: 6000 * MHZ, n: 200 },
    { at: T + HOUR_MS, lo: 1 * MHZ, hi: 6000 * MHZ, n: 100 },
    // two radios at once
    { at: T + HOUR_MS, lo: 24 * MHZ, hi: 1766 * MHZ, n: 100 },
    // a glance
    { at: T + 2 * HOUR_MS, lo: 1 * MHZ, hi: 6000 * MHZ, n: 3 },
    // nothing at T + 3 h, and only another part of the band at T + 4 h
    { at: T + 4 * HOUR_MS, lo: 24 * MHZ, hi: 400 * MHZ, n: 300 },
    { at: T + 5 * HOUR_MS, lo: 1 * MHZ, hi: 6000 * MHZ, n: 50 },
  ];
  const hours = hoursOf(looks);
  assert.equal(hours.length, 6);
  const shares = sharesOf(looks, [[T, 50], [T + HOUR_MS, 200]], 868.3 * MHZ, hours);
  assert.deepEqual(shares.map((s) => s.share), [0.25, 1, null, null, null, 0]);
  assert.equal(rhythmOf(shares), "changing");
  // the latest hours, when there are more than a day of them
  assert.deepEqual(hoursOf([{ ...looks[0], at: T - 40 * HOUR_MS }, looks[0]]).length, 24);
  assert.deepEqual(hoursOf(undefined), []);
});

test("the same every hour, coming and going, or too early to say", () => {
  const s = (...xs: (number | null)[]) => rhythmOf(xs.map((share, i) => ({ at: T + i * HOUR_MS, share })));
  assert.deepEqual([s(1, 0.9, null, 1), s(1, 0, 1), s(0.9, 0.3), s(0.5, null), s(), s(0, 0)], ["steady", "changing", "changing", "short", "short", "short"]);
  // a weak station the detector misses at times, a sensor caught by chance, and one that stopped
  assert.deepEqual([s(0.95, 0.6, 0.8), s(0.04, 0.01, 0.02), s(0.04, 0.03, 0)], ["steady", "steady", "changing"]);
});

test("a copy of the same visit adds its hours and doubles none", () => {
  const looks = (n: number, at = T): Looks => ({ at, lo: 1, hi: 2, n });
  assert.deepEqual(joinLooks([looks(10), looks(5, T + HOUR_MS)], [looks(12)]), [looks(12), looks(5, T + HOUR_MS)]);
  assert.deepEqual(joinHours([[T, 3]], [[T - HOUR_MS, 1], [T, 2]]), [[T - HOUR_MS, 1], [T, 3]]);
  const visit = (l?: Looks[]): Visit => ({ id: T, start: T, last: T, ...(l && { looks: l }) });
  assert.deepEqual(joinVisits(visit([looks(1)]), visit()).looks, [looks(1)]);
  assert.deepEqual(joinVisits(visit(), visit([looks(1)])).looks, [looks(1)]);
  assert.deepEqual(joinEmitters(emitter(100, { hours: [[T, 3]] }), emitter(100, { hours: [[T, 2]] }), 1).hours, [[T, 3]]);
  assert.deepEqual(joinEmitters(emitter(100, { hours: [[T, 3]] }), emitter(100), 1).hours, [[T, 3]]);
});

test("hours that aren't hours are not read from a copy", () => {
  const file = (e: object) => JSON.stringify({ format: "sdretriever-inventory/3", exported: "", visits: [{ id: T, start: T, last: T }], emitters: [e], sessions: [], events: [], aprs: [], devices: [], pictures: [] });
  assert.equal(readCopy(file(emitter(100, { hours: [[T, 3]] }))).rows.emitters.length, 1);
  assert.equal(readCopy(file({ ...emitter(100), hours: [["x"]] })).rows.emitters.length, 0);
  assert.equal(readCopy(file({ ...emitter(100), hours: "yes" })).rows.emitters.length, 0);
});

function emitter(mhz: number, more: Partial<Emitter> = {}): Emitter {
  const freq = mhz * MHZ;
  return { id: Math.round(mhz * 1000), visit: T, freq, freqLo: freq - 100e3, freqHi: freq + 100e3, band: "", category: "broadcast", kind: "continuous", clockSpur: false, peakDb: 20, firstSeen: T, lastSeen: T, seen: 1, radios: ["hackrf"], places: [], ...more } as Emitter;
}
const side = (known: Emitter[], more: Emitter[] = [], looks?: Looks[]) => ({ known: known.map((e) => ({ emitter: e })), all: [...known, ...more], looks });
const mhz = (all: { emitter: Emitter }[]) => all.map((x) => x.emitter.freq / MHZ);

const WIDE: Looks[] = [{ at: T, lo: 1 * MHZ, hi: 6000 * MHZ, n: 9 }];

test("two visits: only then, only now, in both", () => {
  const c = compare(side([emitter(98.3), emitter(144.8), emitter(88)]), side([emitter(98.32), emitter(120), emitter(150)]))!;
  // without the looks counted, a visit covers what lies between its own signals
  assert.deepEqual([mhz(c.gone), mhz(c.fresh), c.both], [[144.8], [120], 1]);
});

test("what one of the visits never looked at isn't missing from it", () => {
  const narrow: Looks[] = [{ at: T, lo: 80 * MHZ, hi: 200 * MHZ, n: 9 }];
  const c = compare(side([emitter(98.3), emitter(433.92)], [], WIDE), side([emitter(100)], [], narrow))!;
  assert.deepEqual([mhz(c.gone), mhz(c.fresh)], [[98.3], [100]]);
});

test("a glance doesn't tell that something is gone", () => {
  const glance: Looks[] = [{ ...WIDE[0], n: 2 }];
  assert.equal(compare(side([emitter(98.3)], [], WIDE), side([], [], glance)), null);
  // two hours of it add up
  assert.equal(compare(side([emitter(98.3)], [], WIDE), side([], [], [{ ...WIDE[0], n: 3 }, { ...WIDE[0], at: T + HOUR_MS, n: 3 }]))!.gone.length, 1);
  assert.equal(compare(side([]), side([])), null);
});

test("a signal that is there but not recognised yet is there", () => {
  const c = compare(side([emitter(98.3)], [], WIDE), side([], [emitter(98.3)], WIDE))!;
  assert.deepEqual([c.gone, c.both], [[], 1]);
});

test("a wide signal is the same wherever its strongest point was", () => {
  const tv = (peak: number) => emitter(peak, { freqLo: 550.1 * MHZ, freqHi: 557.9 * MHZ });
  const c = compare(side([tv(551.7)], [], WIDE), side([tv(555.9)], [], WIDE))!;
  assert.deepEqual([c.gone, c.fresh, c.both], [[], [], 1]);
});

test("another station on the same frequency is another station", () => {
  const station = (pi: number) => emitter(98.3, { rds: { pi, ps: "" } as Emitter["rds"] });
  const c = compare(side([station(0x1234)], [], WIDE), side([station(0x4321)], [], WIDE))!;
  assert.deepEqual([c.gone.length, c.fresh.length, c.both], [1, 1, 0]);
  assert.equal(compare(side([station(0x1234)], [], WIDE), side([emitter(98.3)], [], WIDE))!.both, 1);
});
