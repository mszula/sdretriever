// node --experimental-strip-types --test src/readings.test.ts
// What sensors measured, in words, and what of it is held back in the published build.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { bleFacts } from "./ble.ts";
import type { BleDevice } from "./radio/protocol.ts";
import { readingsText, readingText, tellsOfHome } from "./readings.ts";

test("readings get their units, and an alarm that is off says nothing", () => {
  assert.deepEqual(
    readingsText([{ what: "temperature_C", value: 21.54 }, { what: "humidity", value: 48.6 }, { what: "smoke", value: 0 }, { what: "leak", value: 1 }]),
    ["temperature 21.5 °C", "humidity 49%", "water leak"],
  );
  assert.equal(readingText("battery_ok", true), "battery OK");
  // a field nobody has words for shows as it came
  assert.equal(readingText("some_field", 3), "some field 3");
});

test("every name the decoders give has words", () => {
  const files = ["ble_sensors", "mbus", "zwave_data"].map((f) => readFileSync(new URL(`../../dsp/src/${f}.rs`, import.meta.url), "utf8").split("#[cfg(test)]")[0]);
  const names = new Set(files.flatMap((s) => [...s.matchAll(/"([a-z][a-z0-9]*(?:_[A-Za-z0-9]+)*)"/g)].map((m) => m[1])));
  // formats, and what is not a reading or reads the same in words
  const others = new Set(["count", "invalid", "bthome", "mibeacon", "atc", "pvvx", "ruuvi"]);
  const unworded = [...names].filter((n) => !others.has(n) && readingText(n, 1) === `${n.replace(/_/g, " ")} 1`);
  assert.deepEqual(unworded, []);
  assert.ok(names.size > 40);
});

test("a Bluetooth sensor shows its measurements, but not whether a door is open", () => {
  const d: BleDevice = {
    address: "C0:DE:00:00:00:01", address_kind: "static", packets: 1, pdu_types: {}, category: "sensor", names: [], companies: [], uuids: [], service_data: [],
    appearance: null, tx_power: null, apple: [], apple_model: null, nearby_state: null, nearby_action: null, airplay_ip: null, find_my: null, find_my_kind: null,
    ms_cdp: null, swift_pair: false, fast_pair: null, eddystone: null, ibeacon: null, level_db: -40, freq_offset_hz: 0, radio: 0,
    sensor: { format: "bthome", encrypted: false, readings: [{ what: "temperature_C", value: 20 }, { what: "open", value: 1 }] },
  };
  const facts = bleFacts(d);
  assert.ok(facts.includes("temperature 20.0 °C"), facts.join(" | "));
  assert.ok(!facts.includes("is open"));
  assert.ok(tellsOfHome("open") && !tellsOfHome("temperature_C"));
  assert.ok(bleFacts({ ...d, sensor: { format: "mibeacon", encrypted: true, readings: [] } }).includes("readings encrypted"));
});
