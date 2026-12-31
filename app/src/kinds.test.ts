// node --experimental-strip-types --test src/kinds.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { firstBytes, fits } from "./kept.ts";
import { kindIn, kindLabel, kindsHeard, personal } from "./kinds.ts";
import { PULSES } from "./pulses.ts";
import type { Classification, FromRadio } from "./radio/protocol.ts";

const looks = (cls: string, confidence: number): Classification => ({ class: cls, family: "data", confidence, evidence: [] });

test("a kind is read when a decoder stands behind it", () => {
  assert.equal(kindIn({ classification: looks("dmr", 0.98) }), "dmr");
  assert.equal(kindIn({ classification: looks("fsk_packets", 0.7) }), null);
  assert.equal(kindIn({ classification: looks("ism_device", 0.95), ism: [{ model: "Nexus-TH", id: 1 }] }), "ism_device");
  assert.equal(kindIn({ classification: looks("ism_device", 0.95), ism: [{ model: PULSES, id: "1" }] }), null);
});

test("a session has read a kind once it says something", () => {
  const events = (...models: string[]): FromRadio => ({ type: "ismEvents", events: models.map((model) => ({ model })), seconds: 1 });
  assert.deepEqual(kindsHeard(events()), []);
  assert.deepEqual(kindsHeard(events("Nexus-TH", "LaCrosse-TX", "FANET", PULSES)), ["ism_device", "fanet"]);
  const acars = (count: number): FromRadio => ({ type: "acars", summary: { count, channels_hz: [], aircraft: [], messages: [] }, seconds: 1 });
  assert.deepEqual([kindsHeard(acars(0)), kindsHeard(acars(1))], [[], ["acars"]]);
  const aero = (frames: number): FromRadio => ({ type: "aero", freqHz: 1545.6e6, summary: { on_air: [{ hz: 1545.1e6, bits_s: 600, frames, lost: 0, db: 9 }], news: 0, satellite_deg: null, stations: [], aircraft: [], messages: [], others: 0 }, seconds: 1 });
  assert.deepEqual([kindsHeard(aero(0)), kindsHeard(aero(1))], [[], ["aero"]]);
  assert.deepEqual(kindsHeard({ type: "listening", freqHz: 1 }), []);
});

test("every kind that a session reads has a name", () => {
  for (const k of ["adsb", "aprs", "dmr", "dstar", "ysf", "p25", "nxdn", "dpmr", "m17", "radiosonde", "vdl2", "acars", "hfdl", "aero", "timecode", "navtex", "ft8", "ft4", "js8", "wspr", "ais", "sarsat", "meteor_lrpt", "geosat", "fm_broadcast", "dab", "fanet", "lora", "wmbus", "wpan", "zwave", "btc", "adsl", "ism_device"])
    assert.notEqual(kindLabel(k), k);
});

test("nothing with words to a person is recorded by itself", () => {
  assert.deepEqual(["pocsag", "flex", "dmr", "tetra", "fm_voice", "adsb", "aprs", "lora", "fm_broadcast"].filter(personal), ["pocsag", "flex", "dmr", "tetra", "fm_voice"]);
});

test("recordings leave half of the room to the signals", () => {
  assert.ok(fits(10, { usage: 40, quota: 100 }));
  assert.ok(!fits(11, { usage: 40, quota: 100 }));
  assert.ok(!fits(1, {}));
  // a few seconds of what takes minutes to say hold nothing
  assert.deepEqual(["adsb", "ft8", "navtex"].map((k) => firstBytes(k) > 0), [true, true, false]);
});
