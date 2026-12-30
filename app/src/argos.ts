// Platforms of Argos (dsp/src/argos.rs): buoys, weather stations and tagged animals that report to satellites on 401.65 MHz.
// Which ones were heard, over all captures; what they measured is their owners' and stays unread.
import { trn } from "./i18n.ts";
import type { ArgosPlatform, ArgosReport } from "./radio/protocol.ts";

/** Their band in one narrow capture, for about as long as most take to come round again: a minute, for some up to four. */
export const ARGOS = { hz: 401.65e6, sampleRate: 125_000, seconds: 62 };

/** A flash in their band, as far as the sweep's bins (~100 kHz) can tell. */
export const isArgos = (s: { freq: number; freq_lo: number; freq_hi: number; kind: string }) =>
  s.kind !== "continuous" && Math.abs(s.freq - ARGOS.hz) < 100e3 && s.freq_hi - s.freq_lo <= 400e3;

export type ArgosHeard = { platforms: (Pick<ArgosPlatform, "id" | "bytes" | "hz" | "bursts"> & { seen: number })[]; at: number };

export function mergeArgos(old: ArgosHeard | undefined, r: ArgosReport, now: number): ArgosHeard {
  const by = new Map((old?.platforms ?? []).map((p) => [p.id, p]));
  for (const { id, bytes, hz, bursts, last_s } of r.platforms)
    by.set(id, { id, bytes, hz, bursts: bursts + (by.get(id)?.bursts ?? 0), seen: Math.round(now - Math.max(0, r.seconds - last_s) * 1000) });
  return { platforms: [...by.values()].sort((a, b) => b.seen - a.seen).slice(0, 50), at: now };
}

/** "3 messages, 32 bytes". */
export const argosFacts = (p: ArgosHeard["platforms"][number]): string[] => [trn(p.bursts, "{n} message", "{n} messages"), trn(p.bytes, "{n} byte", "{n} bytes")];
