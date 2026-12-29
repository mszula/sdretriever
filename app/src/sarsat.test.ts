// node --experimental-strip-types --test src/sarsat.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { SarsatBeacon } from "./radio/protocol.ts";
import { notWorth } from "./recognition.ts";
import { beaconFacts, beaconName, inDistress, isSarsat, mergeSarsat } from "./sarsat.ts";

const NOW = 1_796_550_000_000;

const beacon = (more: Partial<SarsatBeacon>): SarsatBeacon => ({
  at_s: 10, freq_hz: 406.028e6, alert: "distress", beacon: "epirb", country: 211, owner: { kind: "mmsi", value: "211999902" }, placed: true, lat: -10.5, lon: -120.25,
  within_m: 62, emergency: [], automatic: null, homing: true, altitude_m: null, acknowledged: false, ...more,
});

test("a beacon heard again keeps its last message", () => {
  const first = mergeSarsat(undefined, { beacons: [beacon({ alert: "self_test" })], bursts: 1, seconds: 54 }, NOW - 100_000);
  const next = mergeSarsat(first, { beacons: [beacon({}), beacon({ beacon: "plb", owner: null, lat: null, lon: null })], bursts: 3, seconds: 54 }, NOW);
  assert.deepEqual(next.beacons.map((b) => [beaconName(b), b.alert, b.count, b.seen]), [
    ["EPIRB 211999902", "distress", 2, NOW - 44_000],
    ["PLB", "distress", 1, NOW - 44_000],
  ]);
});

test("what a beacon says, in words", () => {
  assert.deepEqual(beaconFacts(beacon({ emergency: ["sinking"] }), { lat: -10.5, lon: -120.35 }), [
    "distress alert", "sinking", "Germany", "10°30′ S, 120°15′ W", "11 km east of you", "also on 121.5 MHz",
  ]);
  // a person's gives no place
  assert.deepEqual(beaconFacts(beacon({ beacon: "plb", owner: null, lat: null, lon: null, homing: false })), ["distress alert", "Germany", "sends its position"]);
  const plane = beacon({ alert: "cancelled", beacon: "elt", owner: { kind: "icao", value: "47ABCD" }, placed: false, lat: null, lon: null, homing: null, altitude_m: [1200, 1600] });
  assert.deepEqual([beaconName(plane), ...beaconFacts(plane)], ["ELT 47ABCD", "alert cancelled", "Germany", "1200–1600 m up"]);
  assert.ok(inDistress(beacon({})) && !inDistress(plane));
});

test("one flash in the beacons' band is worth a capture", () => {
  const s = { freq: 406.0e6, freq_lo: 405.95e6, freq_hi: 406.05e6, peak_db: 20, mean_db: 2, activity: 0.02, kind: "bursts" as const, bursts: 1, sweeps: 40, level_db: -60, clock_spur: false, line: false };
  assert.ok(isSarsat(s));
  assert.equal(notWorth(s, "hackrf"), null);
  assert.equal(notWorth({ ...s, freq: 407e6 }, "hackrf"), "brief");
  // a steady line there is somebody's oscillator
  assert.ok(!isSarsat({ ...s, kind: "continuous" }));
});
