// node --experimental-strip-types --test src/alerts.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { aircraftAlerts, alertsIn, beaconAlert, dabAlerts, inJournal, shipAlerts, stationAlerts } from "./alerts.ts";
import type { Aircraft, AisMessage, BroadcastPage, DabService, DabWarning, DscCall, RdsStation, SarsatBeacon } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;

const beacon = (b: Partial<SarsatBeacon>) => ({ id: "20A4E2403FDFF7F", kind: "epirb", mid: 261, mmsi: "261123456", nature: [], ...b }) as SarsatBeacon;
const call = (c: Partial<DscCall>): DscCall => ({
  at_s: 0.5, format: 120, category: 100, from: "261999901", to: null, distress_of: null, nature: null, telecommand: 100, telecommand2: 126, channel: null, eos: 117, ...c,
});
const page = (p: Partial<BroadcastPage>): BroadcastPage => ({ id: 4370, serial: 1, kind: "alert", language: null, page: 1, of: 1, text: "Storm", ...p });

test("a beacon that calls for help says whose it is, a ship's or a person's", () => {
  const ship = beaconAlert(beacon({ nature: ["sinking"] }));
  assert.deepEqual([ship.kind, ship.title, ship.text, inJournal(ship)], ["distress", "Call for help", "MMSI 261123456, ship's beacon (EPIRB), Poland, sinking", true]);
  assert.equal(beaconAlert(beacon({ id: "A0AF413C9400331", kind: "plb", mmsi: null })).text, "A0AF413C9400331, personal beacon (PLB), Poland");
});

test("a ship's distress call and the coast station that passes it on are one alert", () => {
  const calls = [call({ format: 112, category: null }), call({ from: "002619999", format: 116, category: 112, distress_of: "261999901" }), call({}), call({ category: 108, telecommand: 118 })];
  assert.deepEqual(alertsIn({ dsc: { calls, seconds: 1.5 } }, NOW).map((a) => a.text), ["261999901, distress alert"]);
});

test("a warning is told once however many cells send it, a test and a plain message are not", () => {
  const pages = [page({}), page({}), page({ serial: 2, kind: "test" }), page({ serial: 3, kind: "info", text: "Hello" })];
  assert.deepEqual(alertsIn({ broadcasts: pages }, NOW).map((a) => [a.title, a.text]), [["Public warning", "Storm"]]);
  assert.deepEqual(alertsIn({}, NOW), []);
});

test("the homing signal of a beacon is a call for help on a channel for distress, not where people train", () => {
  const homing = { rate: 3, from_hz: 1500, to_hz: 420, distress: true };
  assert.deepEqual(alertsIn({ homing, channel_hz: 121.5e6 }, NOW).map((a) => [a.kind, a.text]), [["distress", "Distress beacon (homing), 121.5 MHz"]]);
  assert.deepEqual(alertsIn({ homing: { ...homing, distress: false }, channel_hz: 121.775e6 }, NOW), []);
});

test("a rescue transponder on AIS is a call for help when it is on for real", () => {
  const ship = (m: Partial<AisMessage>) => ({ last: { mmsi: 970_999_999, name: null, status: 14, lat: null, lon: null, ...m } as AisMessage, messages: 1, first_s: 0, last_s: 1, trail: [] });
  const ships = [ship({ lat: 10.5, lon: 20 }), ship({ mmsi: 972_999_999, status: 15 }), ship({ mmsi: 261_999_901, status: 14 })];
  assert.deepEqual(shipAlerts({ ships }, null).map((a) => [a.key, a.text]), [["ais 970999999", "970999999, rescue transponder (AIS-SART), 10°30′ N, 20°00′ E"]]);
  assert.match(shipAlerts({ ships }, { lat: 10.5, lon: 19.9 })[0].text, /11 km east of you$/);
});

test("an aircraft in an emergency says which", () => {
  const plane = (a: Partial<Aircraft>) => ({ icao: "4840d6", callsign: null, lat: null, lon: null, ...a }) as Aircraft;
  const heard = [plane({ callsign: "DEMO12", squawk: "7700", category: "heavy" }), plane({ icao: "4840d7", squawk: "7000" }), plane({ icao: "4840d8", emergency: "medical" }), plane({ icao: "4840d9", emergency: "fuel" })];
  assert.deepEqual(aircraftAlerts(heard, null).map((a) => a.text), ["DEMO12, emergency, squawk 7700, heavy aircraft", "4840d9, minimum fuel"]);
});

test("an FM station warns while its programme type is the alarm", () => {
  const station = { pi: 0x3a01, ps: "DEMO    ", ps_complete: true, rt: "Stay at home", rt_complete: true, pty: 10 } as RdsStation;
  assert.deepEqual([stationAlerts(station), stationAlerts(null)], [[], []]);
  assert.deepEqual(stationAlerts({ ...station, alarm: true }).map((a) => [a.kind, a.text]), [["warning", "DEMO: Stay at home"]]);
  // it does not wait for the name, nor for the text, which is told when it comes
  assert.deepEqual(stationAlerts({ ...station, alarm: true, ps: "DE      ", ps_complete: false }).map((a) => a.text), ["Stay at home"]);
  const early = stationAlerts({ ...station, alarm: true, rt: "Stay", rt_complete: false });
  assert.deepEqual(early.map((a) => a.text), ["DEMO"]);
  assert.notEqual(early[0].key, stationAlerts({ ...station, alarm: true })[0].key);
});

test("a warning on DAB says who reads it and for where, and one for another place stays in the journal", () => {
  const services = [{ sid: "3211", label: "Radio Demo", short: null, kind: "dab+", subchannel: 3, bitrate_kbps: 64 }] as DabService[];
  const w = (x: Partial<DabWarning>): DabWarning => ({ subchannel: 3, ensemble: null, stage: "start", level: 1, incident: 5, areas: [[10, 20, 11, 21]], complete: true, ...x });
  const told = (x: Partial<DabWarning>, home: { lat: number; lon: number } | null) => dabAlerts({ ensemble_id: "3201", services, warnings: [w(x)] }, home).map((a) => [a.text, a.quiet ?? false]);
  assert.deepEqual(told({}, null), [["Radio Demo, for the area around 10°30′ N, 20°30′ E", false]]);
  assert.deepEqual(told({}, { lat: 10.2, lon: 20.9 }), [["Radio Demo, for where you are", false]]);
  assert.deepEqual(told({}, { lat: 10.5, lon: 19.5 }), [["Radio Demo, for an area 109 km east of you", true]]);
  // part of the area is still to come
  assert.deepEqual(told({ complete: false }, { lat: 10.5, lon: 19.5 })[0][1], false);
  // for everybody who hears it, across the date line, and on another ensemble
  assert.deepEqual(told({ areas: [], stage: "critical" }, { lat: 1, lon: 1 }), [["Radio Demo, for where you are, the most urgent kind", false]]);
  assert.deepEqual(told({ areas: [[0, 171, 9, 189]] }, { lat: 1, lon: -175 }), [["Radio Demo, for where you are", false]]);
  assert.deepEqual(told({ subchannel: null, ensemble: "3102", areas: [] }, { lat: 1, lon: 1 }), [["on another multiplex, EId 3102", false]]);
  // nobody said what it is, and a test isn't told
  assert.deepEqual(told({ stage: null, incident: null, areas: [], complete: false }, null), [["Radio Demo, it may be a test", false]]);
  assert.deepEqual(told({ stage: "test" }, null), []);
});
