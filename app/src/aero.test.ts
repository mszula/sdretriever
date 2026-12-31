// node --experimental-strip-types --test src/aero.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { addAero, AERO_HZ, aeroName, aeroStops, joinAero, satelliteAt } from "./aero.ts";
import type { AeroSummary } from "./radio/protocol.ts";

const T = 1_700_000_000_000;
const acars = (text: string, reg = ".OO-ZZZ") => ({ mode: "2", reg, label: "H1", block_id: "1", flight: "", msg_num: null, text, crc_ok: true });
const plane = (icao: string, reg: string | null, last_s: number, station = 0x44) => ({ icao, reg, station, messages: 1, last_s });
const summary = (more: Partial<AeroSummary>): AeroSummary => ({ on_air: [], news: 1, satellite_deg: null, stations: [], aircraft: [], messages: [], others: 0, ...more });

test("one stop takes in all the channels of a satellite, off them", () => {
  const stops = aeroStops({ minHz: 24e6, maxHz: 1.766e9 });
  assert.equal(stops.length, 1);
  for (const hz of [1544.98e6, 1545.24e6, 1545.98e6, 1546.22e6]) {
    const off = Math.abs(hz - stops[0]);
    assert.ok(off >= 300e3 && off <= 900e3, `${hz} from ${stops[0]}`);
  }
  // a radio that takes in less has two, the slow channels first
  const narrow = aeroStops({ minHz: 24e6, maxHz: 1.766e9 }, 400e3);
  assert.ok(narrow.length === 2 && Math.abs(narrow[0] - AERO_HZ) < 200e3, String(narrow));
});

test("a recording is listened to where it is, also off the usual channels", () => {
  const inside = (minHz: number, maxHz: number) => {
    const [hz, ...more] = aeroStops({ minHz, maxHz });
    assert.ok(hz >= minHz && hz <= maxHz && !more.length, String(hz));
  };
  inside(1544.985e6, 1545.235e6);
  inside(1548.1e6, 1548.4e6);
  assert.deepEqual(aeroStops({ minHz: 88e6, maxHz: 108e6 }), []);
  assert.deepEqual(aeroStops({ minHz: 500e3, maxHz: 260e6 }), []);
});

test("an aircraft known by its address, then by its registration, is one", () => {
  const first = addAero(undefined, summary({ aircraft: [plane("abc011", null, 4)] }), T);
  assert.deepEqual([first.fresh, first.heard.aircraft.map(aeroName)], [[], ["ICAO ABC011"]]);
  const second = addAero(first.heard, summary({ aircraft: [plane("abc011", "OO-ZZZ", 9, 2)] }), T);
  assert.deepEqual(second.fresh.map(aeroName), ["OO-ZZZ"]);
  assert.deepEqual(second.heard.aircraft, [{ icao: "abc011", reg: "OO-ZZZ", station: 2, first: T + 4000, last: T + 9000 }]);
  // a stream that has not heard the registration yet doesn't take it away
  const third = addAero(second.heard, summary({ aircraft: [plane("abc011", null, 1)] }), T + 60_000);
  assert.deepEqual([third.fresh, third.heard.aircraft[0].reg, third.heard.aircraft[0].last], [[], "OO-ZZZ", T + 61_000]);
});

test("the same summary again adds nothing, and messages stand in the order they came", () => {
  const now = summary({
    satellite_deg: -54,
    stations: [{ id: 0x44, name: "Burum", channels_hz: [1545.045e6, 1545.18e6], last_s: 8 }],
    aircraft: [plane("abc011", "OO-ZZZ", 8)],
    // a long message on a slow channel is complete after a later one on another
    messages: [{ t: 8, channel_hz: 1545.18e6, down: false, acars: acars("SECOND") }, { t: 5, channel_hz: 1545.045e6, down: false, acars: acars("FIRST") }],
  });
  const once = addAero(undefined, now, T);
  assert.deepEqual(once.heard.messages.map((m) => m.acars.text), ["FIRST", "SECOND"]);
  const twice = addAero(once.heard, now, T);
  assert.deepEqual(twice, { heard: once.heard, fresh: [] });
});

test("a channel measured a little different is the same one, and the satellite stays named", () => {
  const station = (hz: number[], last_s: number) => ({ id: 0x44, name: "Burum", channels_hz: hz, last_s });
  const old = addAero(undefined, summary({ satellite_deg: -54, stations: [station([1545.045e6, 1545.18e6], 8)] }), T).heard;
  const { heard } = addAero(old, summary({ stations: [station([1545.0454e6, 1545.05e6], 3)] }), T + 60_000);
  assert.deepEqual(heard.stations[0].channels, [1545.0454e6, 1545.05e6, 1545.18e6]);
  assert.equal(heard.satellite, -54);
  // whichever of two lists comes first, the later word counts
  assert.deepEqual(joinAero(heard, old), joinAero(old, heard));
});

test("where a satellite stands", () => {
  assert.deepEqual([-54, 64.5, 144].map(satelliteAt), ["54° W", "64.5° E", "144° E"]);
});
