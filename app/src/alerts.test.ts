// node --experimental-strip-types --test src/alerts.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { alertsIn, beaconAlert, inJournal } from "./alerts.ts";
import type { BroadcastPage, DscCall, SarsatBeacon } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;

const beacon = (b: Partial<SarsatBeacon>) => ({ id: "20A4E2403FDFF7F", kind: "epirb", mid: 261, mmsi: "261123456", nature: [], ...b }) as SarsatBeacon;
const call = (c: Partial<DscCall>): DscCall => ({
  at_s: 0.5, format: 120, category: 100, from: "261999901", to: null, distress_of: null, nature: null, telecommand: 100, telecommand2: 126, channel: null, eos: 117, ...c,
});
const page = (p: Partial<BroadcastPage>): BroadcastPage => ({ id: 4370, serial: 1, kind: "alert", language: null, page: 1, of: 1, text: "Storm", ...p });

test("a beacon that calls for help says whose it is, a person's only that it is one", () => {
  const ship = beaconAlert(beacon({ nature: ["sinking"] }));
  assert.deepEqual([ship.kind, ship.title, ship.text, inJournal(ship)], ["distress", "Call for help", "MMSI 261123456, ship's beacon (EPIRB), Poland, sinking", true]);
  assert.equal(beaconAlert(beacon({ id: "PLB 261 406028", kind: "plb", mmsi: null, withheld: true })).text, "PLB, personal beacon (PLB), Poland, sends its position");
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
