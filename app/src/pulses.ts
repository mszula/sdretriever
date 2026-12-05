// What rtl_433's pulse analyser (-A) says about packets none of its decoders knew: the modulation it guessed, the
// timings, and the bits the guess gives. A remote or sensor rtl_433 has no decoder for still sends the same code
// (a fixed-code remote) or the same shape of message (a sensor) every time, so that is what identifies it.
import type { IsmEvent } from "./radio/protocol.ts";

/** Model name of an unrecognised transmitter in the device lists (rtl_433's own names are brand-model). */
export const PULSES = "pulses";

/** One packet as the analyser described it. `m`: rtl_433's modulation name (OOK_PWM, OOK_PPM, FSK_PCM, …). */
export type PulsePacket = {
  t: number;
  kind: "OOK" | "FSK";
  /** A decoder of rtl_433 produced a message from this packet. */
  known: boolean;
  pulses: number;
  m: string | null;
  shortUs: number | null;
  longUs: number | null;
  syncUs: number | null;
  flex: string | null;
  rows: { bits: number; hex: string }[];
};

/** Splits rtl_433's output (stdout and stderr lines in the order they came) into analysed packets. */
export function parseAnalyser(lines: string[]): PulsePacket[] {
  const out: PulsePacket[] = [];
  let p: PulsePacket | null = null;
  let analysing = false;
  for (const line of lines) {
    const det = /^Detected (OOK|FSK) package\s+@([\d.]+)s/.exec(line);
    if (det) {
      p = { t: Number(det[2]), kind: det[1] as "OOK" | "FSK", known: false, pulses: 0, m: null, shortUs: null, longUs: null, syncUs: null, flex: null, rows: [] };
      out.push(p);
      analysing = false;
      continue;
    }
    if (!p) continue;
    // decoders run between the detection and the analysis
    if (line.startsWith("{") && !analysing) {
      p.known = true;
      continue;
    }
    if (line.startsWith("Analyzing pulses")) {
      analysing = true;
      continue;
    }
    let m = /^Total count:\s*(\d+),/.exec(line);
    if (m) {
      p.pulses = Number(m[1]);
      continue;
    }
    m = /^Attempting demodulation\.\.\. short_width: (\d+), long_width: (\d+), reset_limit: \d+, sync_width: (\d+)/.exec(line);
    if (m) {
      p.shortUs = Number(m[1]);
      p.longUs = Number(m[2]) || null;
      p.syncUs = Number(m[3]) || null;
      continue;
    }
    m = /^Use a flex decoder with -X '([^']+)'/.exec(line);
    if (m) {
      p.flex = m[1];
      p.m = /\bm=([A-Z_]+)/.exec(m[1])?.[1] ?? null;
      continue;
    }
    m = /Analyzer Device codes \[(.*)\]\s*$/.exec(line);
    if (m) for (const r of m[1].matchAll(/\{(\d+)\}([0-9a-f]*)/g)) p.rows.push({ bits: Number(r[1]), hex: r[2] });
  }
  return out;
}

/** Longer codes than this change from message to message (sensor readings, rolling codes): such transmitters are
 *  told apart by the shape of the message, shorter ones (fixed-code remotes) by the code itself. */
const FIXED_MAX_BITS = 32;

/** The unrecognised transmitters in a capture, as device messages: one per code (fixed codes) or per message
 *  shape (longer ones), when it came at least twice or is long enough not to be chance. Packets of the kind
 *  (OOK or FSK) a decoder read in the same capture are left out: most likely the same device, caught badly. */
export function unknownTransmitters(packets: PulsePacket[]): IsmEvent[] {
  type Group = { first: PulsePacket; m: string; bits: number; codes: Map<string, number>; last: string; count: number };
  const groups = new Map<string, Group>();
  const decoded = new Set(packets.filter((p) => p.known).map((p) => p.kind));
  for (const p of packets) {
    if (p.known || !p.m || decoded.has(p.kind)) continue;
    for (const r of p.rows) {
      if (r.bits < 12) continue;
      const key = r.bits <= FIXED_MAX_BITS ? `${p.m}/${r.bits}/${r.hex}` : `${p.m}/${r.bits}`;
      const g = groups.get(key) ?? { first: p, m: p.m, bits: r.bits, codes: new Map(), last: r.hex, count: 0 };
      g.codes.set(r.hex, (g.codes.get(r.hex) ?? 0) + 1);
      g.last = r.hex;
      g.count += 1;
      groups.set(key, g);
    }
  }
  const out: IsmEvent[] = [];
  for (const [key, g] of groups) {
    if (g.count < 2 && g.bits < FIXED_MAX_BITS) continue;
    const p = g.first;
    const ev: IsmEvent = { model: PULSES, id: key, time: `@${p.t}s`, modulation: g.m, bits: g.bits, code: g.last, repeats: g.count };
    if (p.shortUs) ev.short_us = p.shortUs;
    if (p.longUs) ev.long_us = p.longUs;
    if (p.syncUs) ev.sync_us = p.syncUs;
    if (g.codes.size > 1) ev.variants = g.codes.size;
    if (p.flex) ev.flex = p.flex;
    out.push(ev);
  }
  return out;
}
