import assert from "node:assert/strict";
import { test } from "node:test";

import { causeText, mergeRadar, mergeV2x, messagesText, placedStations, radarFacts, stationsText, v2xName } from "./radars.ts";
import type { RadarReport, V2xReport } from "./radio/protocol.ts";

const radar = (over: Partial<RadarReport>): RadarReport => ({
  kind: "surveillance",
  pulses: 400,
  prf_hz: 961.5,
  pri_us: [1000, 1080, 960, 1040, 1120],
  jittered: false,
  width_us: 1,
  rotation_s: 4.8,
  slower_than_s: null,
  steady: false,
  passes: 2,
  modes: [],
  peak_db: 40,
  seconds: 10,
  ...over,
});

test("a radar keeps the turn an earlier capture measured when the beam came by once", () => {
  const a = mergeRadar(undefined, radar({}), 1);
  const b = mergeRadar(a, radar({ rotation_s: null, slower_than_s: 6 }), 2);
  assert.deepEqual([b.rotation_s, b.slower_than_s, b.at], [4.8, null, 2]);
  assert.deepEqual(radarFacts(b), ["turns every 4.8 s", "962 pulses/s, 5 intervals in turn"]);
  // another kind's turn is not this one's
  const c = mergeRadar(b, radar({ kind: "radar", rotation_s: null, slower_than_s: 6 }), 3);
  assert.deepEqual([c.rotation_s, c.slower_than_s], [null, 6]);
  assert.deepEqual(radarFacts(radar({ kind: "ssr", modes: ["A", "C"], pri_us: [], jittered: true, rotation_s: null })), ["modes A, C", "962 pulses/s, irregular"]);
});

test("vehicles on a channel: the latest capture's stations, everything they warned of, packets added up", () => {
  const r = (stations: V2xReport["stations"], warnings: V2xReport["warnings"]): V2xReport => ({ standard: "ITS-G5", packets: 12, stations, warnings, channel: 180, seconds: 0.5 });
  const car = { kind: 5, messages: ["cam"], packets: 4, signed: true };
  const light = { kind: 15, messages: ["spat", "map", "denm"], packets: 6, signed: false };
  const a = mergeV2x(undefined, r([car, car, { kind: 6, messages: ["cam"], packets: 2, signed: true }, light], [{ cause: 3, sub: 4 }]), 1);
  const b = mergeV2x(a, r([car], [{ cause: 95, sub: 0 }, { cause: 3, sub: 4 }]), 2);
  assert.equal(stationsText(a.stations), "2 cars, 1 bus, 1 roadside unit");
  assert.equal(stationsText(b.stations), "1 car");
  assert.deepEqual(b.warnings.map((w) => [w.cause, w.at]), [[95, 2], [3, 2]]);
  assert.equal(b.packets, 24);
  assert.equal(messagesText(b.messages), "CAM, SPaT, MAP, DENM");
  assert.deepEqual([causeText(3), causeText(200), v2xName(b)], ["roadworks", "warning 200", "ITS-G5, channel 180"]);
  // the same over LTE's sidelink; a station whose data could not be read counts too
  const sidelink = mergeV2x(undefined, { ...r([{ kind: 0, messages: [], packets: 3, signed: false }, car], []), standard: "C-V2X", channel: 183 }, 3);
  assert.deepEqual([v2xName(sidelink), stationsText(sidelink.stations)], ["C-V2X, channel 183", "1 car, 1 station"]);
  // a type ETSI has no name for counts as a station
  assert.equal(stationsText([{ kind: 13, messages: ["vam"], packets: 1, signed: true }, car]), "1 car, 1 station");
});

test("vehicles say where they are and how fast they go", () => {
  const at = (kind: number, speed_kmh: number | null, heading: number | null) => ({ kind, messages: ["cam"], packets: 1, signed: true, place: { lat: 52.24, lon: 21.01, speed_kmh, heading } });
  const list = placedStations([at(5, 48, 90), at(6, 0, null), at(15, null, null), { kind: 5, messages: ["cam"], packets: 1, signed: true }], { lat: 52.23, lon: 21.01 });
  assert.deepEqual(list.map((p) => p.name), ["1 car", "1 bus", "1 roadside unit"]);
  assert.match(list[0].facts, /^heading \S+ at 48 km\/h, 1\.1 km \S+ of you$/);
  assert.match(list[1].facts, /^standing, /);
  // without a place of one's own the coordinates are all there is to say
  assert.equal(placedStations([at(15, null, null)], null)[0].facts, "at 52.2400, 21.0100");
});
