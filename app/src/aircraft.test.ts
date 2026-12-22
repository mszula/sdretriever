// node --experimental-strip-types --test src/aircraft.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { mergeAircraft, recent } from "./aircraft.ts";
import type { Aircraft } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;
const MIN = 60_000;

const plane = (icao: string, last_s: number, callsign: string | null = null): Aircraft => ({
  icao, callsign, altitude_ft: 30000, gnss_altitude_ft: null, speed_kt: 420, speed_kind: "GS", track_deg: 90, vertical_rate_fpm: 0,
  lat: 10, lon: 20, position_s: last_s, positions: 1, frames: { "17": 3 }, address_parity: 0, first_s: 0, last_s, level_db: -20, trail: [],
});

test("a later session adds to the aircraft heard before", () => {
  const first = mergeAircraft(undefined, { frames: 900, seconds: 600, aircraft: [plane("aaaaaa", 600), plane("bbbbbb", 300)] }, NOW - 60 * MIN);
  assert.equal(first.aircraft.find((a) => a.icao === "bbbbbb")!.seen, NOW - 65 * MIN);
  const next = mergeAircraft(first, { frames: 20, seconds: 15, aircraft: [plane("cccccc", 15), plane("aaaaaa", 10, "TEST12")] }, NOW);
  assert.deepEqual(next.aircraft.map((a) => a.icao), ["cccccc", "aaaaaa", "bbbbbb"]);
  assert.equal(next.aircraft[1].callsign, "TEST12");
  assert.equal(next.frames, 20);
  // saving the same session again a moment later changes nothing but the times
  const again = mergeAircraft(next, { frames: 20, seconds: 15, aircraft: [plane("cccccc", 15), plane("aaaaaa", 10, "TEST12")] }, NOW);
  assert.equal(again.aircraft.length, 3);
  // the map shows only what flew lately
  assert.deepEqual(recent(again).map((a) => a.icao), ["cccccc", "aaaaaa"]);
});

test("aircraft saved before they had a time take the time of their report", () => {
  const saved = { frames: 5, seconds: 2, aircraft: [plane("dddddd", 1)], at: NOW - 2 * MIN };
  const next = mergeAircraft(saved, { frames: 1, seconds: 1, aircraft: [] }, NOW);
  assert.equal(next.aircraft[0].seen, NOW - 2 * MIN);
});
