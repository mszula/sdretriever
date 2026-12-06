// Listening for 433/868/915 MHz devices: raw IQ from the radio worker, in pieces of 6 s with 2 s overlap (a
// message on the seam is not lost), through rtl_433 at the frequency asked for, and LoRa across the whole stretch.
// Its own worker, so decoding never holds up the USB transfers.
import init, { ism_cu8, lora_scan } from "../dsp/pkg/eter_dsp.js";
import { loraEvents, loraSpan } from "../lora.ts";
import { PULSES } from "../pulses.ts";
import type { LoraPacket } from "./protocol.ts";
import { decode433, deviceKey, eventSeconds, type Rtl433Event } from "./rtl433.ts";

export type ToIsm =
  | { type: "start"; sampleRate: number; offsetHz: number; freqHz: number }
  | { type: "cs8"; data: Uint8Array }
  | { type: "stop" };
export type FromIsm = { events: (Rtl433Event & { at_s: number })[]; seconds: number };

const PIECE_S = 6;
/** Longer than a long LoRa packet (Meshtastic's LongFast: up to 1.6 s), so each is whole in one piece. */
const OVERLAP_S = 2;
const ready = init();
let cfg: { sampleRate: number; offsetHz: number; freqHz: number } | null = null;
let pending: Uint8Array[] = [];
let pendingBytes = 0;
/** Stream seconds at the start of what is pending. */
let pieceStart = 0;
let busy: Promise<void> = Promise.resolve();
/** Recently reported messages, to drop the copy a piece's overlap brings. */
let recent: { key: string; at: number }[] = [];

function piece(c: NonNullable<typeof cfg>, data: Uint8Array, startS: number) {
  busy = busy.then(async () => {
    await ready;
    const cu8 = ism_cu8(data, c.sampleRate, c.offsetHz);
    const events = await decode433(cu8, c.freqHz);
    const fresh: (Rtl433Event & { at_s: number })[] = [];
    // LoRa anywhere in the stretch (a monitor on 868.3 MHz also hears 867–869.5 MHz)
    const packets = lora_scan(data, c.sampleRate, -0.45 * c.sampleRate, 0.45 * c.sampleRate) as LoraPacket[];
    const spans = packets.map(loraSpan);
    for (const ev of loraEvents(packets, c.freqHz - c.offsetHz, startS)) {
      const key = `lora|${deviceKey(ev)}`;
      const at = Number(ev.at_s);
      if (recent.some((r) => r.key === key && Math.abs(r.at - at) < 0.05)) continue;
      recent.push({ key, at });
      fresh.push({ ...ev, at_s: at });
    }
    for (const ev of events) {
      // the pulse analyser sees LoRa's chirps as an unknown transmitter
      if (ev.model === PULSES && spans.some(([a, b]) => eventSeconds(ev) >= a - 0.1 && eventSeconds(ev) <= b + 0.1)) continue;
      const at = startS + eventSeconds(ev);
      const key = deviceKey(ev) + JSON.stringify({ ...ev, time: null, rssi: null, snr: null, noise: null, repeats: null });
      if (recent.some((r) => r.key === key && Math.abs(r.at - at) < 1)) continue;
      recent.push({ key, at });
      fresh.push({ ...ev, at_s: at });
    }
    recent = recent.filter((r) => r.at > startS - 10);
    (postMessage as (m: FromIsm) => void)({ events: fresh, seconds: startS + data.length / 2 / c.sampleRate });
  });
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
    const want = Math.round(cfg.sampleRate * PIECE_S) * 2;
    if (pendingBytes < want) return;
    const all = new Uint8Array(pendingBytes);
    let o = 0;
    for (const p of pending) {
      all.set(p, o);
      o += p.length;
    }
    piece(cfg, all, pieceStart);
    // keep the overlap for the next piece
    const keep = Math.round(cfg.sampleRate * OVERLAP_S) * 2;
    pending = [all.slice(all.length - keep)];
    pendingBytes = keep;
    pieceStart += (all.length - keep) / 2 / cfg.sampleRate;
  }
};
