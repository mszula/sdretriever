// Listening for 433/868/915 MHz devices: raw IQ from the radio worker, in pieces of 6 s with 2 s overlap (a
// message on the seam is not lost), through rtl_433 at the frequency asked for, LoRa across the whole stretch, and
// Wireless M-Bus meters, Z-Wave networks, Sigfox devices, ExpressLRS links and aircraft on ADS-L when their channels are
// in it. In 2.4 GHz: Zigbee, Thread, Bluetooth Classic, and Bluetooth LE's audio broadcasts and drones, in whole
// stretches, one at a time.
// Its own worker, so decoding never holds up the USB transfers.
import init, { adsl_scan, ble_scan, btc_scan, elrs_scan, ism_cu8, lora_scan, meter_scan, sigfox_scan, wpan_scan, zwave_scan } from "../dsp/pkg/sdretriever_dsp.js";
import { auracastEvents } from "../auracast.ts";
import { btcEvents } from "../btc.ts";
import { droneEvents } from "../drones.ts";
import { elrsEvents, elrsKnown, elrsSpans } from "../elrs.ts";
import { adslEvents } from "../gliders.ts";
import { cutShort, loraEvents, loraSpan } from "../lora.ts";
import { meterEvents } from "../meters.ts";
import { PULSES } from "../pulses.ts";
import { sigfoxEvents, sigfoxKey, sigfoxSpans } from "../sigfox.ts";
import { wpanEvents } from "../zigbee.ts";
import { zwaveEvents } from "../zwave.ts";
import type { AdslReport, BleReport, BtcReport, ElrsReport, IsmEvent, LoraPacket, MeterTelegram, SigfoxReport, WpanReport, ZwaveReport } from "./protocol.ts";
import { decode433, deviceKey, eventSeconds, type Rtl433Event } from "./rtl433.ts";

export type ToIsm =
  | { type: "start"; sampleRate: number; offsetHz: number; freqHz: number }
  /** `at`: when the radio handed it over (Date.now(), the clock both workers share). */
  | { type: "cs8"; data: Uint8Array; at: number }
  | { type: "stop" }
  /** A whole stretch of 2.4 GHz, `atS` seconds into the monitoring; answered with the same `ask`. */
  | { type: "wpan"; ask: number; data: Uint8Array; sampleRate: number; centerHz: number; atS: number };
export type FromIsm = { events: IsmEvent[]; seconds: number; ask?: number };

const PIECE_S = 6;
/** Longer than a long LoRa packet (Meshtastic's LongFast: up to 1.6 s), so each is whole in one piece. */
const OVERLAP_S = 2;
/** Meters in modes T and C: one channel, 868.95 MHz, and about 100 kHz each side of it. */
const METERS_HZ = 868.95e6;
const METERS_HALF_HZ = 150e3;
/** Half of what rtl_433 gets around its frequency, and of a LoRa channel. */
const PULSES_HALF_HZ = 500e3;
const LORA_HALF_HZ = 250e3;
/** The three transmissions of a Sigfox message are done within this. */
const SIGFOX_S = 10;
const ready = init();
let cfg: { sampleRate: number; offsetHz: number; freqHz: number } | null = null;
let pending: Uint8Array[] = [];
let pendingBytes = 0;
/** Stream seconds at the start of what is pending. */
let pieceStart = 0;
let busy: Promise<void> = Promise.resolve();
/** When the radio handed over the last bytes pending. */
let pendingAt = 0;
/** Recently reported messages, to drop the copy a piece's overlap brings. */
let recent: { key: string; at: number }[] = [];
/** LoRa packets longer than the overlap that the last piece's end cut off, and that piece: LoRa APRS at SF12 takes
 *  4–5 s. */
let cut: { packets: LoraPacket[]; data: Uint8Array; startS: number } | null = null;

/** The packets the last piece cut off, whole: each looked for once more, on its own channel only, from just before it
 *  began into this piece. */
function rejoin(c: NonNullable<typeof cfg>, data: Uint8Array, startS: number): { packets: LoraPacket[]; startS: number }[] {
  const last = cut;
  cut = null;
  if (!last) return [];
  const bytes = (s: number) => Math.round(s * c.sampleRate) * 2;
  // where this piece goes on from the last one
  const seam = last.data.length - bytes(startS - last.startS);
  return last.packets.map((p) => {
    const [a, b] = loraSpan(p);
    const from = Math.max(0, bytes(a - 0.2));
    const head = last.data.subarray(from);
    const tail = data.subarray(seam, Math.max(seam, seam + bytes(b + 0.2) - last.data.length));
    const whole = new Uint8Array(head.length + tail.length);
    whole.set(head);
    whole.set(tail, head.length);
    const packets = lora_scan(whole, c.sampleRate, p.offset_hz - p.bw_hz, p.offset_hz + p.bw_hz, new Float64Array()) as LoraPacket[];
    return { packets, startS: last.startS + from / 2 / c.sampleRate };
  });
}

/** `handedAt`: when the radio handed over its last bytes. */
function piece(c: NonNullable<typeof cfg>, data: Uint8Array, startS: number, handedAt: number) {
  busy = busy.then(() => decodePiece(c, data, startS, handedAt));
}

async function decodePiece(c: NonNullable<typeof cfg>, data: Uint8Array, startS: number, handedAt: number) {
  await ready;
  const cu8 = ism_cu8(data, c.sampleRate, c.offsetHz);
  const events = await decode433(cu8, c.freqHz);
  const fresh: (Rtl433Event & { at_s: number })[] = [];
  // LoRa anywhere in the stretch (a monitor on 868.3 MHz also hears 867–869.5 MHz). Its search is the slow part:
  // every burst in the band (remotes, sensors) gets tried at each spreading factor and bandwidth, ~9 s a piece on
  // a busy 433 MHz (measured on RTL-SDR, 2026-12-06), while a piece brings 4 s of new samples. When a whole next
  // piece has come in meanwhile, this one skips it: the monitor keeps up and reads every sensor, and LoRa resumes
  // once it has caught up. (The search holds this thread, so what waits sits in the message queue, uncounted:
  // the radio's timestamps tell.)
  const behind = (Date.now() - handedAt) / 1000;
  const centerHz = c.freqHz - c.offsetHz;
  const elrs = elrs_scan(data, c.sampleRate, centerHz) as ElrsReport | null;
  // what is left of ExpressLRS's packets looks like LoRa without a header
  const known = (p: LoraPacket) =>
    !p.header && (elrs?.links ?? []).some((l) => elrsSpans(l, centerHz + p.offset_hz, LORA_HALF_HZ).some(([a, b]) => p.at_s > a && p.at_s < b));
  const packets =
    behind > PIECE_S - OVERLAP_S
      ? []
      : (lora_scan(data, c.sampleRate, -0.45 * c.sampleRate, 0.45 * c.sampleRate, elrsKnown(elrs, centerHz)) as LoraPacket[]).filter((p) => !known(p));
  const seconds = data.length / 2 / c.sampleRate;
  const joined = rejoin(c, data, startS);
  const unfinished = packets.filter((p) => cutShort(p, seconds));
  if (unfinished.length) cut = { packets: unfinished, data, startS };
  const hearsMeters = Math.abs(METERS_HZ - centerHz) + METERS_HALF_HZ < 0.5 * c.sampleRate;
  const meters = hearsMeters ? (meter_scan(data, c.sampleRate, centerHz) as MeterTelegram[]) : [];
  const zwave = zwave_scan(data, c.sampleRate, centerHz) as ZwaveReport | null;
  const sigfox = sigfox_scan(data, c.sampleRate, centerHz) as SigfoxReport | null;
  const adsl = adsl_scan(data, c.sampleRate, centerHz) as AdslReport | null;
  // when the decoders heard something, with some room: a telegram is a few milliseconds long. Aircraft get less room,
  // as each sends every second and would hide the rest
  const around = (at: number, room = 0.1): [number, number] => [at - room, at + room];
  const spans = [
    ...packets.map(loraSpan).map(([a, b]): [number, number] => [a - 0.1, b + 0.1]),
    ...meters.map((t) => around(t.at_s)),
    ...(zwave?.networks ?? []).map((n) => around(n.first_s)),
    ...(sigfox?.messages ?? []).flatMap(sigfoxSpans),
    ...(elrs?.links ?? []).flatMap((l) => elrsSpans(l, c.freqHz, PULSES_HALF_HZ)),
    ...(adsl?.times ?? []).map((at) => around(at, 0.02)),
  ];
  // `within`: a message may come again up to this much later, s
  const own = (evs: IsmEvent[], from: string, id: (ev: Rtl433Event) => string = deviceKey, within = 0.05) => {
    for (const ev of evs as Rtl433Event[]) {
      const key = `${from}|${id(ev)}`;
      const at = Number(ev.at_s);
      if (recent.some((r) => r.key === key && Math.abs(r.at - at) < within)) continue;
      recent.push({ key, at });
      fresh.push({ ...ev, at_s: at });
    }
  };
  for (const j of joined) own(loraEvents(j.packets, centerHz, j.startS), "lora");
  own(loraEvents(packets, centerHz, startS), "lora");
  own(meterEvents(meters, centerHz, startS), "meter");
  if (zwave) own(zwaveEvents(zwave, startS), "zwave");
  if (sigfox) own(sigfoxEvents(sigfox, startS), "sigfox", sigfoxKey, SIGFOX_S);
  if (elrs) own(elrsEvents(elrs, startS), "elrs");
  if (adsl) own(adslEvents(adsl, startS), "adsl");
  for (const ev of events) {
    // the pulse analyser sees LoRa's chirps, the meters' telegrams, Z-Wave, Sigfox, ExpressLRS and ADS-L as an unknown transmitter
    if (ev.model === PULSES && spans.some(([a, b]) => eventSeconds(ev) >= a && eventSeconds(ev) <= b)) continue;
    const at = startS + eventSeconds(ev);
    const key = deviceKey(ev) + JSON.stringify({ ...ev, time: null, rssi: null, snr: null, noise: null, repeats: null });
    if (recent.some((r) => r.key === key && Math.abs(r.at - at) < 1)) continue;
    recent.push({ key, at });
    fresh.push({ ...ev, at_s: at });
  }
  recent = recent.filter((r) => r.at > startS - 10);
  (postMessage as (m: FromIsm) => void)({ events: fresh, seconds: startS + seconds });
}

async function searchWpan(m: Extract<ToIsm, { type: "wpan" }>) {
  await ready;
  let events: IsmEvent[] = [];
  try {
    const r = wpan_scan(m.data, m.sampleRate, m.centerHz) as WpanReport | null;
    if (r) events = wpanEvents(r, m.centerHz, m.atS);
    const b = btc_scan(m.data, m.sampleRate, m.centerHz) as BtcReport | null;
    if (b) events = [...events, ...btcEvents(b, m.atS)];
    const l = ble_scan(m.data, m.sampleRate, m.centerHz) as BleReport | null;
    if (l) events = [...events, ...auracastEvents(l, m.atS), ...droneEvents(l, m.atS)];
  } catch (e) {
    // the monitor waits for an answer before it goes on
    console.error("Zigbee and Bluetooth search failed", e);
  }
  (postMessage as (m: FromIsm) => void)({ events, seconds: m.atS + m.data.length / 2 / m.sampleRate, ask: m.ask });
}

onmessage = (e: MessageEvent<ToIsm>) => {
  const m = e.data;
  if (m.type === "start") {
    cfg = { sampleRate: m.sampleRate, offsetHz: m.offsetHz, freqHz: m.freqHz };
    pending = [];
    pendingBytes = 0;
    pieceStart = 0;
    recent = [];
    cut = null;
  } else if (m.type === "wpan") {
    busy = busy.then(() => searchWpan(m));
  } else if (m.type === "stop") {
    cfg = null;
    cut = null;
    pending = [];
    pendingBytes = 0;
  } else if (cfg) {
    pending.push(m.data);
    pendingBytes += m.data.length;
    pendingAt = m.at;
    const want = Math.round(cfg.sampleRate * PIECE_S) * 2;
    if (pendingBytes < want) return;
    const all = new Uint8Array(pendingBytes);
    let o = 0;
    for (const p of pending) {
      all.set(p, o);
      o += p.length;
    }
    piece(cfg, all, pieceStart, pendingAt);
    // keep the overlap for the next piece
    const keep = Math.round(cfg.sampleRate * OVERLAP_S) * 2;
    pending = [all.slice(all.length - keep)];
    pendingBytes = keep;
    pieceStart += (all.length - keep) / 2 / cfg.sampleRate;
  }
};
