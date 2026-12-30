// node --experimental-strip-types --test src/sarsat.test.ts
// The distress beacons of a visit: one list for captures and monitors, a self-test apart from an alert.
import assert from "node:assert/strict";
import { test } from "node:test";

import { joinVisits, readCopy } from "./copy.ts";
import type { SarsatBeacon } from "./radio/protocol.ts";
import { addSarsat, beaconFacts, beaconName, beaconPlace, beaconState, isSarsat, joinSarsat, type BeaconSaved } from "./sarsat.ts";
import type { Visit } from "./visits.ts";

const said = (b: Partial<SarsatBeacon> = {}): SarsatBeacon => ({
  id: "20A4E2403FDFF7F", kind: "epirb", mid: 261, test: false, cancelled: false, mmsi: "261123456", call: null, registration: null, icao: null, operator: null,
  serial: null, approval: null, lat: null, lon: null, within_m: null, altitude_m: null, nature: [], automatic: null, homing: true, ...b,
});
const heard = (at: number, b: Partial<SarsatBeacon> = {}) => ({ ...said(b), hz: 406.0372e6, db: 20, bursts: 1, first_s: at, last_s: at });
const T = 1_796_212_800_000;

test("a beacon is one thing however often it is heard, and its self-test another", () => {
  const once = addSarsat(undefined, { beacons: [heard(10, { lat: 48.5, lon: -30.25, within_m: 90 })] }, T);
  assert.deepEqual([once[0].first, once[0].last, "bursts" in once[0]], [T + 10_000, T + 10_000, false]);
  // the same report again a second later, then a message that lost its second half
  const again = addSarsat(once, { beacons: [heard(10, { lat: 48.5, lon: -30.25, within_m: 90 })] }, T);
  assert.deepEqual(again, once);
  const later = addSarsat(again, { beacons: [heard(60, { lat: 48.5, lon: -30.3, within_m: 20_000 }), heard(70, { test: true })] }, T);
  assert.deepEqual(later.map((b) => [b.test, b.lon, b.within_m, b.first, b.last]), [[true, null, null, T + 70_000, T + 70_000], [false, -30.25, 90, T + 10_000, T + 60_000]]);
  // whichever way round two lists come together
  const [a, b] = [once, addSarsat(undefined, { beacons: [heard(60)] }, T)];
  assert.deepEqual(joinSarsat(a, b), joinSarsat(b, a));
});

test("who, what and where", () => {
  const ship = said({ lat: 48.5, lon: -30.25, within_m: 90, nature: ["sinking"] });
  assert.deepEqual([beaconName(ship), beaconState(ship), ...beaconFacts(ship)], ["MMSI 261123456", "alert", "ship's beacon (EPIRB)", "Poland", "sinking"]);
  assert.equal(beaconPlace(ship, { lat: 48.5, lon: -30 }), "at 48.5000, -30.2500, 18 km west of you");
  assert.equal(beaconPlace({ ...ship, within_m: 20_000 }), "48°30′ N, 30°15′ W ±20 km");
  const aircraft = said({ kind: "elt", mmsi: null, icao: "48ABCD", operator: "ABC", altitude_m: [4000, 4800], automatic: true, cancelled: true });
  assert.deepEqual([beaconName(aircraft), beaconState(aircraft), ...beaconFacts(aircraft)], ["ICAO 48ABCD", "called off", "aircraft's beacon (ELT)", "Poland", "operator ABC", "altitude 4000–4800 m", "switched on by itself"]);
  const person = said({ id: "A0AF413C9400331", kind: "plb", mmsi: null, serial: 20_261, test: true, lat: 48.5, lon: -30.25, within_m: 90 });
  assert.deepEqual([beaconName(person), beaconState(person), ...beaconFacts(person), beaconPlace(person)], ["A0AF413C9400331", "self-test", "personal beacon (PLB)", "Poland", "at 48.5000, -30.2500"]);
  const unknown = said({ id: "A0A800000004321", kind: null, mmsi: null });
  assert.deepEqual([beaconName(unknown), beaconState(unknown), ...beaconFacts(unknown), beaconPlace(unknown)], ["A0A800000004321", "alert", "distress beacon", "Poland", null]);
  assert.equal(beaconState(said({ kind: "reference" })), null);
});

test("a copy of the visits has them, unless they make no sense", () => {
  const visit = (...sarsat: object[]) => ({ id: T, start: T, last: T, sarsat }) as unknown as Visit;
  const [b] = addSarsat(undefined, { beacons: [heard(10)] }, T);
  const older: BeaconSaved = { ...b, first: T, last: T };
  assert.deepEqual(joinVisits(visit(b), visit(older)).sarsat!.map((x) => [x.first, x.last]), [[T, T + 10_000]]);
  const file = JSON.stringify({ format: "sdretriever-inventory/5", visits: [visit(b), { ...visit({ id: "1", last: T }), id: T + 1 }] });
  const { rows, unread } = readCopy(file);
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("a flash in their band is worth a minute of it", () => {
  const flash = { freq: 406.05e6, freq_lo: 406.0e6, freq_hi: 406.1e6, kind: "bursts" };
  assert.deepEqual([flash, { ...flash, kind: "continuous" }, { ...flash, freq: 405.3e6 }, { ...flash, freq_hi: 406.6e6 }].map(isSarsat), [true, false, false, false]);
});
