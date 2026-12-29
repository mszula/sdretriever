// node --experimental-strip-types --test src/hfdl.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { addHfdl, HFDL_HZ, hfdlStops, planeName } from "./hfdl.ts";
import type { HfdlSummary } from "./radio/protocol.ts";

const DAY = 86_400_000;
const NOON = 20_000 * DAY + DAY / 2;
type Plane = HfdlSummary["aircraft"][number];
const plane = (p: Partial<Plane>): Plane => ({ icao: null, flight: null, reg: null, lat: null, lon: null, at_s: null, station: 7, messages: 0, last_s: 1, ...p });
const summary = (aircraft: Plane[], more: Partial<HfdlSummary> = {}): HfdlSummary => ({ bursts: 1, lost: 0, channels_hz: [], stations: [], aircraft, messages: [], ...more });

test("the stops cover every band, the likeliest first", () => {
  const hackrf = { minHz: 1e6, maxHz: 6e9 };
  const stops = hfdlStops(hackrf);
  assert.equal(stops.length, 9);
  assert.ok(Math.abs(stops[0] - HFDL_HZ) < 1e6, String(stops[0]));
  // each edge of the bands within what the decoder takes of 2 MS/s, and the tuning off the channels
  for (const hz of [2.85e6, 3.5e6, 5.73e6, 6.525e6, 8.815e6, 10.1e6, 11.4e6, 13.2e6, 15.1e6, 18.03e6, 22e6]) assert.ok(stops.some((s) => Math.abs(s - hz) <= 0.9e6), String(hz));
  assert.ok(stops.every((s) => !(s >= 8.815e6 && s <= 9.04e6) && !(s >= 13.2e6 && s <= 13.36e6)));
  // a radio that takes in less stops more often
  const narrow = hfdlStops({ minHz: 10e3, maxHz: 260e6, gap: [31e6, 60e6] }, 400e3);
  assert.ok(narrow.length > stops.length && narrow[0] > 8.8e6 && narrow[0] < 9.1e6);
});

test("a recording has the stops inside it, a radio above short waves none", () => {
  const [hz, ...more] = hfdlStops({ minHz: 13.118e6, maxHz: 13.502e6 });
  assert.deepEqual(more, []);
  assert.ok(hz >= 13.118e6 && hz <= 13.502e6);
  assert.deepEqual(hfdlStops({ minHz: 24e6, maxHz: 1.7e9 }), []);
});

test("an aircraft known by its address, then by its flight, is one", () => {
  const first = addHfdl(undefined, summary([plane({ icao: "abcdef" })]), NOON, 1);
  assert.deepEqual(first.fresh.map(planeName), ["ICAO ABCDEF"]);
  const second = addHfdl(first.heard, summary([plane({ icao: "abcdef", flight: "XY0123", lat: 50, lon: -20, at_s: 43_100, last_s: 20 })]), NOON, 2);
  assert.deepEqual(second.fresh.map(planeName), ["XY0123"]);
  assert.equal(second.heard.bursts, 3);
  const [a, ...more] = second.heard.aircraft;
  assert.deepEqual(more, []);
  assert.deepEqual([a.icao, a.flight, a.lat, a.lon, a.first, a.last], ["abcdef", "XY0123", 50, -20, NOON + 1000, NOON + 20_000]);
  assert.equal(a.there, NOON - 100_000);
  // the flight under another registration is another aircraft
  const third = addHfdl(second.heard, summary([plane({ icao: "123456", flight: "XY0123" })]), NOON + DAY, 1);
  assert.equal(third.heard.aircraft.length, 2);
});

test("a position from before midnight, and an older one that comes later", () => {
  const midnight = 20_001 * DAY;
  const one = addHfdl(undefined, summary([plane({ flight: "XY0123", lat: 50, lon: -20, at_s: 86_300, last_s: 5 })]), midnight, 1).heard;
  assert.equal(one.aircraft[0].there, midnight - 100_000);
  const two = addHfdl(one, summary([plane({ flight: "XY0123", lat: 49, lon: -10, at_s: 86_000, last_s: 9 })]), midnight, 1).heard;
  assert.deepEqual([two.aircraft[0].lat, two.aircraft[0].there, two.aircraft[0].last], [50, midnight - 100_000, midnight + 9000]);
});

test("the same summary again adds nothing but its bursts", () => {
  const acars = { mode: "2", reg: ".G-ABCD", label: "H1", block_id: "1", flight: "XY0123", msg_num: null, text: "FUEL 9.8", crc_ok: true };
  const now = summary([plane({ reg: "G-ABCD", flight: "XY0123" })], {
    stations: [{ id: 7, name: "Shannon", squitters: 1, channels_hz: [8.942e6], last_s: 3 }],
    messages: [{ t: 1, channel_hz: 8.942e6, down: true, acars }],
  });
  const one = addHfdl(undefined, now, NOON, 1);
  const two = addHfdl(one.heard, now, NOON, 0);
  assert.deepEqual(two.heard, one.heard);
  assert.deepEqual(two.fresh, []);
  // the same station on another frequency at the next stop
  const next = addHfdl(two.heard, summary([], { stations: [{ id: 7, name: "Shannon", squitters: 1, channels_hz: [5.547e6], last_s: 2 }] }), NOON + 60_000, 1).heard;
  assert.deepEqual(next.stations, [{ id: 7, name: "Shannon", channels: [5.547e6, 8.942e6], last: NOON + 62_000 }]);
});
