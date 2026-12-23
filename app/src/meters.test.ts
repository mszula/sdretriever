// node --experimental-strip-types --test src/meters.test.ts
// Meters' telegrams (as dsp/src/wmbus.rs and rtl_433 hand them over) turned into device messages without readings.
import assert from "node:assert/strict";
import { test } from "node:test";

// a tiny localStorage, so the "my meter" gate (public build, nothing shown unless the meter is the user's own) can
// be exercised here; without Vite, SHOW_ALL_READINGS is already false, i.e. the published build's behaviour
const box = new Map<string, string>();
(globalThis as { localStorage?: Storage }).localStorage = {
  getItem: (k: string) => box.get(k) ?? null,
  setItem: (k: string, v: string) => void box.set(k, v),
  removeItem: (k: string) => void box.delete(k),
} as Storage;

import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { METER, meterEvents, setOwnMeter, withoutReadings } from "./meters.ts";
import type { MeterTelegram } from "./radio/protocol.ts";

const telegram: MeterTelegram = { at_s: 0.5, offset_hz: 250_300, mode: "T", maker: "APA", number: "00123456", version: 27, kind: 7, encrypted: true, snr_db: 14.26 };

/** A Diehl/IZAR PRIOS water meter, whose readings the decoder recovered. */
const prios: MeterTelegram = { at_s: 1, offset_hz: 40_000, mode: "T", maker: "SAP", number: "2140E12A", version: 204, kind: 1, encrypted: null, readings: { total_l: 123_456, prev_l: 123_000 }, snr_db: 12 };

test("a telegram becomes a device with the number printed on the meter", () => {
  const [ev] = meterEvents([telegram], 868.7e6, 4);
  assert.deepEqual([ev.model, ev.id, ev.at_s, ev.freq], [METER, "00123456", 4.5, 868.95]);
  assert.equal(ismModel(ev), "Water meter");
  assert.equal(ismIdentity(ev), "Apator 00123456");
  assert.deepEqual(ismFacts(ev), ["Wireless M-Bus, mode T", "readings encrypted"]);
});

test("what the telegram leaves out stays unsaid, an unknown maker keeps its letters", () => {
  const [ev] = meterEvents([{ ...telegram, maker: "XQZ", kind: 99, encrypted: null }], 868.7e6);
  assert.equal([ismModel(ev), ismIdentity(ev)].join(" "), "Meter XQZ 00123456");
  assert.deepEqual(ismFacts(ev), ["Wireless M-Bus, mode T"]);
});

test("rtl_433's readings are dropped, and its modes T and C left to our decoder", () => {
  const ev = { time: "@1.5s", model: METER, mode: "S", M: "KAM", id: 123456, version: 1, type: 4, type_string: "Heat", data: "a1b2", energy_kWh: 1234, ST: 0, rssi: -3 };
  const kept = withoutReadings(ev)!;
  assert.deepEqual(kept, { time: "@1.5s", model: METER, mode: "S", M: "KAM", id: "00123456", version: 1, type: 4, rssi: -3, encrypted: false });
  assert.deepEqual(ismFacts(kept), ["Wireless M-Bus, mode S", "readings not encrypted"]);
  assert.equal(withoutReadings({ ...ev, mode: "T" }), null);
});

test("a PRIOS telegram carries its registers and reads as a water meter", () => {
  const [ev] = meterEvents([prios], 868.95e6);
  assert.deepEqual([ev.total_l, ev.prev_l], [123_456, 123_000]);
  // its raw type byte is not a water type, but readings mean it is a water meter
  assert.equal(ismModel(ev), "Water meter");
});

test("readings stay hidden until the meter is marked as the user's own", () => {
  const [ev] = meterEvents([prios], 868.95e6);
  // published build, not yet mine: no reading on screen
  assert.ok(!ismFacts(ev).some((f) => f.includes("m³")), ismFacts(ev).join(" | "));
  setOwnMeter("2140E12A", true);
  const facts = ismFacts(ev);
  assert.equal(facts.filter((f) => f.includes("m³")).length, 2, facts.join(" | "));
  setOwnMeter("2140E12A", false);
  assert.ok(!ismFacts(ev).some((f) => f.includes("m³")));
});

test("an open meter's values are its owner's too, and keep the kind the meter gives", () => {
  const heat: MeterTelegram = { ...telegram, number: "20261223", maker: "KAM", kind: 4, encrypted: false, values: [{ what: "energy_kWh", value: 1234.5 }, { what: "supply_temperature_C", value: 61 }] };
  const [ev] = meterEvents([heat], 868.7e6);
  assert.equal(ismModel(ev), "Heat meter");
  assert.deepEqual(ismFacts(ev), ["Wireless M-Bus, mode T", "readings not encrypted"]);
  setOwnMeter("20261223", true);
  const facts = ismFacts(ev);
  assert.ok(facts.includes("energy 1234.50 kWh") && facts.includes("supply 61.0 °C"), facts.join(" | "));
  setOwnMeter("20261223", false);
});
