// node --experimental-strip-types --test src/hams.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { callCountry } from "./callsigns.ts";
import { addHams, bandName, evenMinuteIn, hadItsTurn, hamsStops, HAMS_HZ, locatorPlace, watts } from "./hams.ts";
import { farOffset } from "./locate.ts";
import type { HamsSummary } from "./radio/protocol.ts";

type Heard = HamsSummary["stations"][number];
const NOON = Date.UTC(2026, 11, 29, 12);
const heard = (more: Partial<Heard>): Heard => ({ call: "K1ABC", mode: "ft8", dial_hz: 14_074e3, db: -12.4, locator: "FN42", power_dbm: null, text: "CQ K1ABC FN42", count: 1, first_s: 0.5, last_s: 0.5, ...more });
const summary = (...stations: Heard[]): HamsSummary => ({ stations, read: stations.length });

test("a stop takes in all of its band, away from the radio's own spike", () => {
  const stops = hamsStops({ minHz: 1e6, maxHz: 6e9 });
  assert.deepEqual(stops.slice(0, 3).map(bandName), ["20 m", "17 m", "30 m"]);
  assert.equal(stops.length, 15);
  for (const hz of HAMS_HZ.slice(1).filter((x) => x > 1e6)) {
    const off = Math.min(...stops.map((s) => Math.abs(hz + 1500 - s)));
    // the narrowest stream is Airspy HF+'s 432 kS/s
    assert.ok(off > 5e3 && off + 1500 < 0.46 * 432e3, `${hz}: ${off}`);
    const mirrors = stops.flatMap((s) => HAMS_HZ.map((x) => 2 * s - x - 1500));
    assert.ok(mirrors.every((m) => Math.abs(m - hz - 1500) > 5e3), `mirror on ${hz}`);
  }
  assert.deepEqual(hamsStops({ minHz: 24e6, maxHz: 1766e6 }).map(bandName), ["12 m", "10 m", "6 m", "4 m", "2 m", "70 cm", "23 cm"]);
  assert.deepEqual(hamsStops({ minHz: 88e6, maxHz: 108e6 }), []);
});

test("a band's turn is one whole transmission of WSPR, by the clock", () => {
  const s = 1000;
  assert.ok(!hadItsTurn(NOON - s, NOON + 117 * s) && hadItsTurn(NOON - s, NOON + 118 * s));
  // it came in the middle of one, so the next one counts
  assert.ok(!hadItsTurn(NOON + 30 * s, NOON + 119 * s) && hadItsTurn(NOON + 30 * s, NOON + 238 * s));
  assert.deepEqual([NOON, NOON + 30 * s, NOON + 119.5 * s].map(evenMinuteIn), [120, 90, 0.5]);
});

test("one line for a station, with the place it gave before", () => {
  const first = addHams(undefined, summary(heard({}), heard({ call: "G0XYZ", locator: null })), NOON);
  const again = addHams(first, summary(heard({ locator: null, text: "G0XYZ K1ABC RR73", last_s: 60.5, dial_hz: 7074e3 })), NOON);
  assert.deepEqual(again.map((s) => [s.call, s.locator, s.text, s.hz, s.last - s.first]), [["K1ABC", "FN42", "G0XYZ K1ABC RR73", 7074e3, 60_000], ["G0XYZ", null, "CQ K1ABC FN42", 14_074e3, 0]]);
  // the same summary once more changes nothing, and neither does an older word
  assert.deepEqual(addHams(again, summary(heard({})), NOON), again);
});

test("places and powers", () => {
  assert.deepEqual(locatorPlace("JJ00"), { lat: 0.5, lon: 1 });
  const p = locatorPlace("FN42aa")!;
  assert.ok(Math.abs(p.lat - 42.0208) < 1e-3 && Math.abs(p.lon + 71.9583) < 1e-3);
  assert.equal(locatorPlace("ZZ99"), null);
  assert.deepEqual([23, 37, 0].map(watts), ["200 mW", "5 W", "1 mW"]);
  // a quarter of the way round, over the pole and over the date line
  const quarter = farOffset({ lat: 0, lon: 0 }, { lat: 0, lon: 90 });
  assert.ok(Math.abs(quarter.m - 10_007_500) < 1000 && Math.abs(quarter.deg - 90) < 1e-6);
  const near = farOffset({ lat: 60, lon: 179 }, { lat: 60, lon: -179 });
  assert.ok(near.m < 112_000 && near.deg > 80 && near.deg < 90);
});

test("the country of a call sign", () => {
  const of = Object.entries({
    K1ABC: "US", W9XYZ: "US", AA7X: "US", G0XYZ: "GB", "2E0ABC": "GB", SP9XYZ: "PL", "3Z9A": "PL", DL1ABC: "DE", JA1ABC: "JP", BV2A: "TW", BY1A: "CN", UR5ABC: "UA", UA3ABC: "RU",
    HB9ABC: "CH", HB0A: "LI", "3DA0AB": "SZ", "3D2AB": "FJ", SU1AB: "EG", "9A1AB": "HR", "4X1AB": "IL",
    "PJ4/K1ABC": "BQ", "F/G0XYZ": "FR", "K1ABC/VE3": "CA", "K1ABC/P": "US", "K1ABC/4": "US", "K1ABC/MM": null, "4U1UN": null, Q1ABC: null,
  });
  for (const [call, iso] of of) assert.equal(callCountry(call), iso, call);
});
