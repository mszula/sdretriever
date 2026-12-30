// node --experimental-strip-types --test src/aircraft.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { aircraftAlarm, aircraftAttitude, aircraftSpeeds, codeFacts, lastingEmergencies, mergeAircraft, recent } from "./aircraft.ts";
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

test("codes heard in replies to modes A and C stay when tracking adds aircraft", () => {
  const code = (c: string, altitude_ft: number | null) => ({ code: c, replies: 12, altitude_ft, level_db: 20 });
  const first = mergeAircraft(undefined, { frames: 0, seconds: 1.5, aircraft: [], mode_ac: [code("2615", 6200), code("0420", 4500)] }, NOW - MIN);
  assert.deepEqual(first.mode_ac!.map((m) => m.code), ["2615", "0420"]);
  const tracked = mergeAircraft(first, { frames: 30, seconds: 10, aircraft: [plane("aaaaaa", 9)] }, NOW);
  assert.equal(tracked.mode_ac!.length, 2);
  const next = mergeAircraft(tracked, { frames: 0, seconds: 1.5, aircraft: [], mode_ac: [code("7700", null)] }, NOW);
  assert.deepEqual(next.mode_ac!.map((m) => m.code), ["7700", "2615", "0420"]);
  assert.deepEqual(codeFacts(next.mode_ac![0]), ["emergency", "12 replies"]);
  assert.deepEqual(codeFacts(next.mode_ac![2]), ["or 1,372 m", "12 replies"]);
});

test("what an aircraft answers to radars: its code, air speeds and heading", () => {
  const a = { ...plane("aaaaaa", 1), squawk: "2341", indicated_kt: 280, true_kt: 441, mach: 0.784, heading_deg: 84.4, selected_heading_deg: 90, roll_deg: -0.4 };
  assert.deepEqual(aircraftSpeeds(a), ["420 kt GS", "280 kt IAS", "441 kt TAS", "Mach 0.78"]);
  assert.deepEqual(aircraftAttitude(a), ["magnetic heading 84°", "set to 90°"]);
  assert.deepEqual(aircraftAttitude({ ...a, roll_deg: -24.6 }).at(-1), "banked 25°");
  assert.equal(aircraftAlarm(a), null);
  assert.equal(aircraftAlarm({ ...a, squawk: "7600" }), "radio failure");
  // what it declares says more than the general code
  assert.equal(aircraftAlarm({ ...a, squawk: "7700", emergency: "medical" }), "medical emergency");
  // one saved before any of this was read, and one that gave its airspeed only
  assert.deepEqual([aircraftSpeeds(plane("bbbbbb", 1)), aircraftAttitude(plane("bbbbbb", 1)), aircraftAlarm(plane("bbbbbb", 1))], [["420 kt GS"], [], null]);
  assert.deepEqual(aircraftSpeeds({ ...a, speed_kt: 281, speed_kind: "IAS", true_kt: null, mach: null }), ["281 kt IAS"]);
});

test("an emergency counts when it lasts, not when a code is dialled past one", () => {
  const since = new Map<string, number>();
  const at = (last_s: number, squawk: string | null, emergency: "general" | "medical" | null = null) => lastingEmergencies(since, [{ ...plane("aaaaaa", 1), last_s, squawk, emergency }]).length;
  // from 7000 to 7612 by way of 7600
  assert.deepEqual([at(10, "7000"), at(12, "7600"), at(14, "7612"), at(40, "7612")], [0, 0, 0, 0]);
  assert.deepEqual([at(50, "7700"), at(55, "7700"), at(60, "7700"), at(70, "7000")], [0, 0, 1, 0]);
  // an aircraft out of range says nothing more
  assert.deepEqual([at(80, "7700"), at(82, "7700"), at(82, "7700")], [0, 0, 0]);
  // what ambulance flights always say
  assert.deepEqual([at(100, "1234", "medical"), at(130, "1234", "medical")], [0, 0]);
  assert.deepEqual([at(140, null, "general"), at(150, null, "general")], [0, 1]);
});
