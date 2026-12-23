// node --experimental-strip-types --test src/lora.test.ts
// LoRa packets (as dsp/src/lora.rs hands them over) turned into device messages, and what the device list says.
import assert from "node:assert/strict";
import { test } from "node:test";

import { cutShort, GATEWAY, LORA_APRS, LORAWAN, MESHCORE, MESHTASTIC, hwName, isPlaced, loraEvents, loraFacts, loraIdentity, loraSpan, mergeMessage } from "./lora.ts";
import type { LoraPacket, Mesh } from "./radio/protocol.ts";
import { textsOf } from "./texts.ts";

const HOME = { lat: 10, lon: 20 };

const base: LoraPacket = {
  at_s: 0.25,
  offset_hz: 5200,
  sf: 11,
  bw_hz: 250e3,
  sync_word: 0x2b,
  inverted: false,
  header: true,
  length: 55,
  cr: 1,
  has_crc: true,
  crc_ok: true,
  ldro: false,
  snr_db: 12.34,
  lorawan: null,
  mesh: null,
  core: null,
  aprs: null,
  fanet: null,
};

const mesh = (m: Partial<Mesh>): Mesh => ({
  from: "!2f6a91c4",
  to: "!ffffffff",
  broadcast: true,
  id: 1,
  hop_limit: 3,
  hop_start: 3,
  want_ack: false,
  via_mqtt: false,
  channel: 8,
  relay: 0xc4,
  preset: "LongFast",
  decrypted: true,
  port: 4,
  user: null,
  battery: null,
  voltage: null,
  temperature: null,
  humidity: null,
  pressure: null,
  text: null,
  lat: null,
  lon: null,
  altitude_m: null,
  precision_m: null,
  ...m,
});

test("a Meshtastic node: its name from node info, its battery from telemetry", () => {
  const info = loraEvents([{ ...base, mesh: mesh({ user: { id: "!2f6a91c4", long_name: "SDRetriever demo", short_name: "SDRT", hw_model: 43, role: 0 } }) }], 869.52e6)[0];
  assert.equal(info.model, MESHTASTIC);
  assert.equal(info.id, "!2f6a91c4");
  assert.equal(info.freq, 869.525);
  assert.equal(loraIdentity(info), "SDRetriever demo (SDRT), !2f6a91c4");
  const later = loraEvents([{ ...base, mesh: mesh({ port: 67, battery: 87, hop_limit: 2 }) }], 869.52e6, 30)[0];
  assert.equal(later.at_s, 30.25);
  // no name in the telemetry message: the merged one keeps the earlier
  const merged = mergeMessage(info, later);
  assert.equal(merged.name, "SDRetriever demo");
  assert.equal(merged.battery, 87);
  const facts = loraFacts(merged);
  assert.ok(facts.includes("Heltec V3"), facts.join("; "));
  assert.ok(facts.includes("battery 87%"), facts.join("; "));
  assert.ok(facts.includes("1 hop away"), facts.join("; "));
  assert.ok(facts.includes("public channel LongFast"), facts.join("; "));
});

test("texts to everybody stay, the last few of them, and copies count once", () => {
  const say = (text: string) => loraEvents([{ ...base, mesh: mesh({ port: 1, text }) }], 869.52e6)[0];
  const said = ["one", "two", "two", "three", "four", "five", "six"].map(say).reduce(mergeMessage);
  assert.deepEqual(textsOf(said), ["two", "three", "four", "five", "six"]);
  assert.equal(loraFacts(said)[0], "“six”");
  // a message between two nodes says nothing here, and what was said before stays
  assert.equal(textsOf(mergeMessage(said, loraEvents([{ ...base, mesh: mesh({ port: 1, broadcast: false }) }], 869.52e6)[0])).length, 5);
});

test("a node's latest place replaces the one before, accuracy and all", () => {
  const at = (m: Partial<Mesh>) => loraEvents([{ ...base, mesh: mesh({ port: 3, ...m }) }], 869.52e6)[0];
  const rough = at({ lat: 10.02, lon: 20, precision_m: 2918.2, altitude_m: 140 });
  assert.deepEqual([rough.accuracy_m, rough.alt_m, isPlaced(rough)], [2918, 140, true]);
  assert.ok(loraFacts(rough, HOME).includes("2.2 km north (±2.9 km)"), loraFacts(rough, HOME).join("; "));
  const exact = mergeMessage(rough, at({ lat: 10.01, lon: 20 }));
  assert.deepEqual([exact.lat, exact.accuracy_m, exact.alt_m], [10.01, undefined, undefined]);
  assert.ok(loraFacts(exact, HOME).includes("1.1 km north of you"));
  // told to one node only: that it has one
  const told = at({ broadcast: false });
  assert.ok(!isPlaced(told) && loraFacts(told, HOME).includes("shares its position"));
});

test("MeshCore's public channel has a line of its own", () => {
  const core = { kind: "channel_message", hops: 1, node: null, text: "Demo Alice: hello" };
  const ev = loraEvents([{ ...base, sf: 8, bw_hz: 62.5e3, sync_word: 0x12, core }], 869.6e6)[0];
  assert.deepEqual([ev.id, ev.channel, loraIdentity(ev)], [undefined, "public", "public channel"]);
  assert.deepEqual(loraFacts(ev), ["“Demo Alice: hello”", "SF8, 62.5 kHz"]);
});

test("a packet on a private channel says so", () => {
  const ev = loraEvents([{ ...base, mesh: mesh({ preset: null, decrypted: false, port: null }) }], 869.52e6)[0];
  assert.ok(loraFacts(ev).includes("private channel"));
});

test("LoRaWAN uplinks are their device, downlinks the gateway's", () => {
  const lw = { mtype: "data_up", dev_addr: "260B1234", dev_eui: null, join_eui: null, fcnt: 513, port: 2, network: "ttn", adr: true };
  const up = loraEvents([{ ...base, sf: 7, bw_hz: 125e3, sync_word: 0x34, lorawan: lw }], 868.1e6)[0];
  assert.equal(up.model, LORAWAN);
  assert.equal(loraIdentity(up), "DevAddr 260B1234");
  assert.deepEqual(loraFacts(up), ["The Things Network", "frame 513", "port 2", "SF7, 125 kHz"]);
  const down = loraEvents([{ ...base, sf: 9, bw_hz: 125e3, sync_word: 0x34, inverted: true, has_crc: false, crc_ok: null, lorawan: { ...lw, mtype: "data_down" } }], 869.52e6)[0];
  assert.equal(down.model, GATEWAY);
  assert.equal(down.id, undefined);
  assert.equal(down.to, "260B1234");
});

test("a garbled or cut-off packet is no device", () => {
  assert.equal(loraEvents([{ ...base, crc_ok: false, mesh: null }], 868e6).length, 0);
  assert.equal(loraEvents([{ ...base, crc_ok: null, mesh: null }], 868e6).length, 0);
});

test("other LoRa: told apart by its settings and sync word", () => {
  const a = loraEvents([{ ...base, sync_word: 0x12 }], 868e6)[0];
  const b = loraEvents([{ ...base, sync_word: 0x12, at_s: 9 }], 868e6)[0];
  const c = loraEvents([{ ...base, sync_word: 0x34 }], 868e6)[0];
  assert.equal(a.id, b.id);
  assert.notEqual(a.id, c.id);
  assert.equal(loraIdentity(a), "SF11, 250 kHz");
});

test("board names", () => {
  assert.equal(hwName(43), "Heltec V3");
  assert.equal(hwName(9), "RAK4631");
  assert.equal(hwName(4), "T-Beam");
  assert.equal(hwName(69), "Heltec Mesh Node T114");
  assert.equal(hwName(255), "DIY");
});

test("a packet's time on the air covers its preamble and payload", () => {
  // SF11 at 250 kHz: 8.192 ms symbols; 55 bytes with CRC at 4/5 is 8 + 10 × 5 symbols after the preamble
  const [a, b] = loraSpan(base);
  assert.ok(Math.abs(b - 0.25 - 58 * 0.008192) < 1e-9, String(b));
  assert.ok(a < 0.25 - 16 * 0.008192);
});

test("a MeshCore node by its advert, and the traffic of a network nobody signs", () => {
  const node = { id: "a1b2c3d4", role: "repeater" as const, name: "Hilltop", lat: 10.02, lon: 20 };
  const [ev, other] = loraEvents(
    [
      { ...base, sf: 8, bw_hz: 62.5e3, sync_word: 0x12, core: { kind: "advert", hops: 2, node, text: null } },
      { ...base, sf: 8, bw_hz: 62.5e3, sync_word: 0x12, core: { kind: "message", hops: null, node: null, text: null } },
    ],
    869.6e6,
  );
  assert.deepEqual([ev.model, ev.id, loraIdentity(ev)], [MESHCORE, "a1b2c3d4", "Hilltop, a1b2c3d4"]);
  assert.deepEqual(loraFacts(ev), ["repeater", "2 hops away", "shares its position", "SF8, 62.5 kHz"]);
  assert.deepEqual(loraFacts(ev, HOME)[2], "2.2 km north of you");
  assert.deepEqual([other.model, other.id, loraIdentity(other)], [MESHCORE, undefined, ""]);
  assert.deepEqual(loraFacts(other), ["traffic between nodes", "SF8, 62.5 kHz"]);
});

test("a LoRa APRS station: who it is, where, its weather and comment", () => {
  const aprs = {
    call: "DEMOWX-13",
    kind: "weather" as const,
    symbol: "weather",
    lat: 10.02,
    lon: 20,
    ambiguity_m: 900,
    altitude_m: 151.7,
    weather: { wind_dir: 90, wind_kmh: 8, gust_kmh: 19.3, temp_c: 5, humidity: 85, pressure_hpa: 1013.2, rain_1h_mm: null },
    comment: "LoRa demo",
    device: "gateway" as const,
    hops: 0,
  };
  const ev = loraEvents([{ ...base, sf: 12, bw_hz: 125e3, sync_word: 0x12, aprs }], 433.77e6)[0];
  assert.equal(ev.model, LORA_APRS);
  assert.equal(loraIdentity(ev), "DEMOWX-13");
  const facts = loraFacts(ev).join("; ");
  assert.ok(facts.includes("LoRa demo") && facts.includes("5") && facts.includes("SF12, 125 kHz"), facts);
  assert.ok(facts.includes("shares its position"), facts);
  assert.deepEqual([ev.lat, ev.lon, ev.accuracy_m, ev.alt_m], [10.02, 20, 900, 152]);
  const near = loraFacts(ev, HOME);
  assert.ok(near.includes("2.2 km north (±900 m)") && near.includes("152 m above sea level"), near.join("; "));
});

test("a packet the capture's end cut off is known by its missing CRC", () => {
  const long = { ...base, sf: 12, bw_hz: 125e3, length: 70, at_s: 4, crc_ok: null };
  assert.equal(cutShort(long, 6), true);
  // whole ones, and ones that never had a CRC, are not looked for again
  assert.equal(cutShort({ ...long, crc_ok: true }, 6), false);
  assert.equal(cutShort({ ...long, has_crc: false }, 6), false);
  assert.equal(cutShort({ ...long, at_s: 0.1 }, 60), false);
});
