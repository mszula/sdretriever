// Listening for 433/868/915 MHz devices: raw IQ from the radio worker, in pieces of 6 s with 2 s overlap (a
// message on the seam is not lost), through rtl_433 at the frequency asked for, LoRa across the whole stretch, and
// Wireless M-Bus meters when their channel is in it.
// Its own worker, so decoding never holds up the USB transfers.
import init, { ism_cu8, lora_scan, meter_scan } from "../dsp/pkg/sdretriever_dsp.js";
import { loraEvents, loraSpan } from "../lora.ts";
import { meterEvents } from "../meters.ts";
import { PULSES } from "../pulses.ts";
import type { IsmEvent, LoraPacket, MeterTelegram } from "./protocol.ts";
import { decode433, deviceKey, eventSeconds, type Rtl433Event } from "./rtl433.ts";

export type ToIsm =
  | { type: "start"; sampleRate: number; offsetHz: number; freqHz: number }
  /** `at`: when the radio handed it over (Date.now(), the clock both workers share). */
  | { type: "cs8"; data: Uint8Array; at: number }
  | { type: "stop" };
export type FromIsm = { events: (Rtl433Event & { at_s: number })[]; seconds: number };

const PIECE_S = 6;
/** Longer than a long LoRa packet (Meshtastic's LongFast: up to 1.6 s), so each is whole in one piece. */
const OVERLAP_S = 2;
/** Meters in modes T and C: one channel, 868.95 MHz, and about 100 kHz each side of it. */
const METERS_HZ = 868.95e6;
const METERS_HALF_HZ = 150e3;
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
  const packets = behind > PIECE_S - OVERLAP_S ? [] : (lora_scan(data, c.sampleRate, -0.45 * c.sampleRate, 0.45 * c.sampleRate) as LoraPacket[]);
  const centerHz = c.freqHz - c.offsetHz;
  const hearsMeters = Math.abs(METERS_HZ - centerHz) + METERS_HALF_HZ < 0.5 * c.sampleRate;
  const meters = hearsMeters ? (meter_scan(data, c.sampleRate, centerHz) as MeterTelegram[]) : [];
  // a telegram is a few milliseconds long
  const spans = [...packets.map(loraSpan), ...meters.map((t): [number, number] => [t.at_s, t.at_s])];
  const own = (evs: IsmEvent[], from: string) => {
    for (const ev of evs as Rtl433Event[]) {
      const key = `${from}|${deviceKey(ev)}`;
      const at = Number(ev.at_s);
      if (recent.some((r) => r.key === key && Math.abs(r.at - at) < 0.05)) continue;
      recent.push({ key, at });
      fresh.push({ ...ev, at_s: at });
    }
  };
  own(loraEvents(packets, centerHz, startS), "lora");
  own(meterEvents(meters, centerHz, startS), "meter");
  for (const ev of events) {
    // the pulse analyser sees LoRa's chirps and the meters' telegrams as an unknown transmitter
    if (ev.model === PULSES && spans.some(([a, b]) => eventSeconds(ev) >= a - 0.1 && eventSeconds(ev) <= b + 0.1)) continue;
    const at = startS + eventSeconds(ev);
    const key = deviceKey(ev) + JSON.stringify({ ...ev, time: null, rssi: null, snr: null, noise: null, repeats: null });
    if (recent.some((r) => r.key === key && Math.abs(r.at - at) < 1)) continue;
    recent.push({ key, at });
    fresh.push({ ...ev, at_s: at });
  }
  recent = recent.filter((r) => r.at > startS - 10);
  (postMessage as (m: FromIsm) => void)({ events: fresh, seconds: startS + data.length / 2 / c.sampleRate });
}

onmessage = (e: MessageEvent<ToIsm>) => {
  const m = e.data;
  if (m.type === "start") {
    cfg = { sampleRate: m.sampleRate, offsetHz: m.offsetHz, freqHz: m.freqHz };
    pending = [];
    pendingBytes = 0;
    pieceStart = 0;
    recent = [];
  } else if (m.type === "stop") {
    cfg = null;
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
