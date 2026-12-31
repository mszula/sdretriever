// node --experimental-strip-types --test src/auracast.test.ts
// Bluetooth LE's extended advertising (as dsp/src/ble.rs hands it over): public audio broadcasts and drones as device
// messages, and where the capture that follows it goes.
import assert from "node:assert/strict";
import { test } from "node:test";

import { alertsIn } from "./alerts.ts";
import { auracastEvents } from "./auracast.ts";
import { bleChannelHz, followHz, mergeBle } from "./ble-channels.ts";
import { bleFacts, categoryLabel } from "./ble.ts";
import { droneEvents, droneMark, dronesOf } from "./drones.ts";
import { cardAndBeside, hasOwnPage, ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { kindsIn } from "./kinds.ts";
import { mergeMessage } from "./lora.ts";
import type { BleBroadcast, BleDevice, BleReport, Drone, Identified, IsmEvent } from "./radio/protocol.ts";

const device = (o: Partial<BleDevice> = {}): BleDevice => ({
  address: "DA:98:76:54:32:10", address_kind: "static", packets: 3, pdu_types: { AUX_ADV_IND: 3 }, category: "other", names: [], companies: [], uuids: [], service_data: [], appearance: null,
  tx_power: null, apple: [], apple_model: null, nearby_state: null, nearby_action: null, airplay_ip: null, find_my: null, find_my_kind: null, ms_cdp: null, swift_pair: false, fast_pair: null,
  eddystone: null, ibeacon: null, level_db: -40, freq_offset_hz: 0, radio: 0, channel: 5, snr_db: 17.6, ...o,
});
const report = (devices: BleDevice[], o: Partial<BleReport> = {}): BleReport => ({ packets: 3, channels: [5], follows: [], seconds: 0.5, devices, radios: devices.length, ...o });
const gym: BleBroadcast = { id: 0x5d30a1, name: "Gym TV 2", encrypted: false, standard: true, high: false };
const drone: Drone = { id: "0000DEMO0002", id_kind: "serial", kind: 2, status: "airborne", lat: 10.01, lon: 20, altitude_m: null, height_m: 48, height_over: "takeoff", speed_ms: 6, climb_ms: 0, heading_deg: 140 };

test("a broadcast is one entry with its name, who may listen, and its quality", () => {
  const [ev] = auracastEvents(report([device({ category: "broadcast", broadcast: gym }), device()]), 30);
  assert.deepEqual([ev.id, ev.at_s, ev.freq, ev.snr], ["5D30A1", 30, 2414, 18]);
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "Auracast Gym TV 2");
  assert.deepEqual(ismFacts(ev), ["open to everybody", "standard quality"]);
  const [cinema] = auracastEvents(report([device({ broadcast: { ...gym, encrypted: true, high: true } })]));
  assert.deepEqual(ismFacts(cinema), ["encrypted, takes a code", "standard and high quality"]);
  // a packet without the public announcement takes nothing away
  const [bare] = auracastEvents(report([device({ broadcast: { id: 0x5d30a1, name: null, encrypted: null, standard: false, high: false } })]));
  assert.equal(ismIdentity(bare), "5D30A1");
  assert.deepEqual(ismFacts(bare), []);
  assert.deepEqual([ismIdentity(mergeMessage(ev, bare)), ismFacts(mergeMessage(ev, bare))], ["Gym TV 2", ["open to everybody", "standard quality"]]);
});

test("a drone heard in Bluetooth beside another signal is listed with the others, once", () => {
  const [ev] = droneEvents(report([device({ category: "drone", drone, long_range: true })]));
  assert.deepEqual([ev.id, ismModel(ev), ismIdentity(ev)], ["0000DEMO0002", "Drone 0000DEMO0002", ""]);
  assert.equal(ismFacts(ev, { lat: 10, lon: 20 }).at(-1), "1.1 km north of you");
  const beside = (message: IsmEvent, last: number) => ({ key: "k", model: message.model, count: 1, first: 0, last, message });
  const [got, ...more] = dronesOf([], [beside(ev, 20), beside({ model: "Auracast", id: "5D30A1" }, 30)]);
  assert.equal(more.length, 0);
  assert.deepEqual([got.key, got.at, got.drone], ["0000DEMO0002", 20, drone]);
  assert.deepEqual([droneMark(got)!.lat, droneMark(got)!.track_deg, droneMark(got)!.callsign], [10.01, 140, "Drone 0000DEMO0002"]);
  assert.deepEqual(alertsIn({ ism: [ev] }, 0).map((a) => [a.kind, a.key]), [["drone", "drone 0000DEMO0002"]]);
  // one that has not said its number goes by its address, and has no place on the map yet
  const [silent] = droneEvents(report([device({ drone: { ...drone, id: null, id_kind: null, lat: null, lon: null } })]));
  assert.equal(silent.id, "DA:98:76:54:32:10");
  const [quiet] = dronesOf([], [beside(silent, 1)]);
  assert.deepEqual([quiet.drone.id, droneMark(quiet)], [null, null]);
  // what it said before stays
  assert.equal(mergeMessage(ev, { ...silent, id: ev.id }).lat, 10.01);
});

test("both go to their own pages, whatever signal the capture was made for", () => {
  const events = [...auracastEvents(report([device({ broadcast: gym })])), ...droneEvents(report([device({ drone })]))];
  for (const cls of ["ble", "wifi", "btc"]) assert.deepEqual(cardAndBeside(events, cls), { card: null, beside: events });
  assert.ok(events.every(hasOwnPage));
  const wifi = { classification: { class: "wifi", family: "wifi", confidence: 0.99, evidence: [] }, ism: events } as unknown as Identified;
  assert.ok(kindsIn(wifi).includes("ble"));
});

test("on a Bluetooth LE card", () => {
  assert.equal(categoryLabel("broadcast"), "Auracast");
  assert.deepEqual(bleFacts(device({ broadcast: gym, long_range: true })), ["broadcast “Gym TV 2”", "open to everybody", "standard quality", "long range"]);
});

test("the capture that follows keeps the channel it began on and holds what it can", () => {
  assert.deepEqual([0, 10, 11, 36, 37, 38, 39].map((ch) => bleChannelHz(ch) / 1e6), [2404, 2424, 2428, 2478, 2402, 2426, 2480]);
  assert.equal(followHz({ channels: [37], follows: [30] }), 2411e6);
  assert.equal(followHz({ channels: [39], follows: [1, 2] }), 2471e6);
  // 2418 to 2424 MHz, and one far above
  assert.ok([7, 8, 9, 10].every((ch) => Math.abs(bleChannelHz(ch) - followHz({ channels: [38], follows: [7, 8, 9, 10, 33] })!) <= 9e6));
  // nowhere to go, or gone there already; results from before the app knew
  assert.equal(followHz({ channels: [37], follows: [] }), null);
  assert.equal(followHz({ channels: [5, 37], follows: [5] }), null);
  assert.equal(followHz({ channels: [37] }), null);
});

test("what follows adds to the card", () => {
  const phone = device({ address: "4A:00:00:00:00:01", radio: 0 });
  const twin = device({ address: "4A:00:00:00:00:02", radio: 0 });
  const old = { ...report([phone, twin], { channels: [37], follows: [5], packets: 9, radios: 1 }), at: 1 };
  const next = { ...report([device({ broadcast: gym }), { ...phone, packets: 5 }], { channels: [5, 37], radios: 2 }), at: 2 };
  const got = mergeBle(old, next);
  assert.deepEqual([got.at, got.packets, got.channels, got.devices.map((d) => [d.address.slice(-2), d.packets])], [2, 12, [5, 37], [["10", 3], ["01", 5], ["02", 3]]]);
});
