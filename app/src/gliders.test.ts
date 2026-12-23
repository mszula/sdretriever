// node --experimental-strip-types --test src/gliders.test.ts
// Aircraft and weather stations on FANET (dsp/src/lora_mac.rs) and ADS-L (adsl.rs) as device messages. Made-up addresses
// and places.
import assert from "node:assert/strict";
import { test } from "node:test";

import { adslEvents, gliderFacts, gliderHz, gliderMark, isGlider } from "./gliders.ts";
import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { isLora, loraEvents, mergeMessage } from "./lora.ts";
import type { AdslAircraft, Fanet, LoraPacket } from "./radio/protocol.ts";
import { REGIONS } from "./region.ts";

const fanet = (o: Partial<Fanet> = {}): Fanet => ({
  address: "DE:2A3B", kind: "tracking", category: "paraglider", name: null, lat: 10.02, lon: 20, alt_m: 1240.4, speed_ms: 9.72, climb_ms: 1.52, track_deg: 90.3,
  temp_c: null, humidity: null, pressure_hpa: null, wind_ms: null, gust_ms: null, wind_deg: null, state: null, text: null, ...o,
});
const nothing = { category: null, lat: null, lon: null, alt_m: null, speed_ms: null, climb_ms: null, track_deg: null };
const packet = (f: Fanet, at_s = 0.5): LoraPacket => ({
  at_s, offset_hz: 0, sf: 7, bw_hz: 250e3, sync_word: 0xf1, inverted: false, header: true, length: 20, cr: 1, has_crc: true, crc_ok: true, ldro: false, snr_db: 9,
  lorawan: null, mesh: null, core: null, aprs: null, fanet: f,
});
const event = (f: Fanet) => loraEvents([packet(f)], 868.2e6)[0];
const heard = (message: ReturnType<typeof event>) => ({ d: { key: "k", model: message.model, count: 1, first: 0, last: 0, message } });

const adsl = (o: Partial<AdslAircraft> = {}): AdslAircraft => ({
  address: "3F00AA", address_kind: "ogn", category: "glider", emergency: false, airborne: true, lat: 10, lon: 20.05, alt_m: 900, speed_ms: 25, climb_ms: -0.8, track_deg: 180,
  packets: 3, first_s: 0.2, last_s: 2.1, snr_db: 14, freq_hz: 868.2004e6, ...o,
});

test("a paraglider says where it is and how it flies", () => {
  const ev = event(fanet());
  assert.ok(isGlider(ev) && !isLora(ev), "it has its own place, not among LoRa's nodes");
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "FANET DE:2A3B");
  assert.deepEqual(ismFacts(ev), ["paraglider", "altitude 1240 m", "heading east at 35 km/h", "climbing 1.5 m/s"]);
  assert.equal(gliderFacts(ev, { lat: 10, lon: 20 }).at(-1), "2.2 km north of you");
});

test("its name comes in a packet of its own and stays", () => {
  const m = mergeMessage(event(fanet({ kind: "name", name: "Demo Pilot", ...nothing })), event(fanet()));
  assert.equal(ismIdentity(m), "Demo Pilot, DE:2A3B");
  const back = mergeMessage(m, event(fanet({ kind: "name", name: "Demo Pilot", ...nothing })));
  assert.equal(back.alt_m, 1240);
});

test("landed and back in the air", () => {
  const down = event(fanet({ kind: "ground", state: "needs_ride", ...nothing }));
  const landed = mergeMessage(event(fanet()), down);
  // neither where it was last seen in the air nor how fast it went
  assert.deepEqual(gliderFacts(landed, { lat: 10, lon: 20 }), ["paraglider", "needs a ride"]);
  assert.equal(gliderMark(heard(landed)), null);
  assert.ok(!ismFacts(mergeMessage(landed, event(fanet()))).includes("needs a ride"));
});

test("on the ground it may say where it stands, and it writes to everybody around", () => {
  const down = event(fanet({ kind: "ground", state: "needs_ride", ...nothing, lat: 10.01, lon: 20 }));
  const landed = mergeMessage(event(fanet()), down);
  assert.deepEqual(gliderFacts(landed, { lat: 10, lon: 20 }), ["paraglider", "needs a ride", "1.1 km north of you"]);
  const wrote = mergeMessage(landed, event(fanet({ kind: "message", text: "wind is picking up", ...nothing })));
  assert.deepEqual([wrote.lat, gliderFacts(wrote).at(-1)], [10.01, "“wind is picking up”"]);
});

test("a thermal it reports is not where it is", () => {
  const m = mergeMessage(event(fanet()), event(fanet({ kind: "thermal", category: null, lat: 10.5, lon: 20.5, climb_ms: 4, alt_m: 900, wind_ms: 5, wind_deg: 90 })));
  assert.deepEqual([m.lat, m.lon, m.alt_m, m.climb_ms, m.wind_avg_m_s], [10.02, 20, 1240, 1.5, undefined]);
});

test("a weather station has its readings and no arrow on the map", () => {
  const ev = event(fanet({ kind: "service", ...nothing, lat: 10, lon: 20, temp_c: 12.44, wind_ms: 4.4, gust_ms: 7.8, wind_deg: 270 }));
  assert.deepEqual(ismFacts(ev), ["weather station", "temperature 12.4 °C", "wind 4.4 m/s", "gusts 7.8 m/s", "wind direction 270°"]);
  assert.equal(gliderMark(heard(ev)), null);
});

test("aircraft that hide their address are counted together, without a place", () => {
  const secret = adsl({ address: "", address_kind: "random", category: "drone" });
  const [known, hidden, ...more] = adslEvents({ aircraft: [secret, adsl(), { ...secret, first_s: 0.1, lat: 11 }], packets: 9, times: [], other: 0, seconds: 1 }, 5);
  assert.equal(more.length, 0);
  assert.equal(ismIdentity(known), "3F00AA");
  assert.deepEqual([hidden.at_s, hidden.lat, hidden.address], [5.1, undefined, undefined]);
  assert.equal(`${ismModel(hidden)}, ${ismFacts(hidden).join(", ")}`, "ADS-L, 2 aircraft that hide their addresses");
  assert.equal(gliderMark(heard(hidden)), null);
});

test("ADS-L aircraft, and their marks on the map", () => {
  const [ev] = adslEvents({ aircraft: [adsl()], packets: 3, times: [], other: 0, seconds: 2.5 }, 10);
  assert.equal(ev.at_s, 10.2);
  assert.equal(ev.freq, 868.2);
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "ADS-L 3F00AA");
  assert.deepEqual(ismFacts(ev), ["glider", "altitude 900 m", "heading south at 90 km/h", "sinking 0.8 m/s"]);
  const mark = gliderMark(heard(ev))!;
  assert.deepEqual([mark.icao, mark.lat, mark.lon, mark.track_deg], ["3F00AA", 10, 20.05, 180]);
  const [lost] = adslEvents({ aircraft: [adsl({ lat: null, lon: null, emergency: true })], packets: 1, times: [], other: 0, seconds: 1 });
  assert.equal(gliderMark(heard(lost)), null);
  assert.equal(ismFacts(lost)[0], "EMERGENCY");
});

test("the monitor for gliders reaches FANET's channels in every region", () => {
  const at = Object.fromEntries(REGIONS.map((r) => [r.id, gliderHz(r) / 1e6]));
  // Europe's sensor monitor covers FANET and ADS-L; Japan's and Korea's LoRa monitor covers FANET's 923.2 MHz
  assert.deepEqual([at.europe, at.japan, at.korea, at.north_america, at.australia], [868.3, 922.4, 922.4, 920.8, 920.8]);
  // between two channels where firmwares disagree, or zones meet
  assert.equal(at.china, 922);
  assert.equal(at.asia, 867.2);
  for (const r of REGIONS) for (const ch of r.fanet) assert.ok(Math.abs(gliderHz(r) - ch) <= 1.5e6, `${r.id} ${ch}`);
});
