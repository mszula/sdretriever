// node --experimental-strip-types --test src/meters.test.ts
// Meters' telegrams (as dsp/src/wmbus.rs and rtl_433 hand them over) turned into device messages without readings.
import assert from "node:assert/strict";
import { test } from "node:test";

import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { METER, meterEvents, withoutReadings } from "./meters.ts";
import type { MeterTelegram } from "./radio/protocol.ts";

const telegram: MeterTelegram = { at_s: 0.5, offset_hz: 250_300, mode: "T", maker: "APA", number: "00123456", version: 27, kind: 7, encrypted: true, snr_db: 14.26 };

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
