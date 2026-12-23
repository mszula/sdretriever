// How far a radio's clock is off, measured on transmitters whose frequency is known exactly.
import type { Identified } from "./radio/protocol.ts";

/** One measurement: when, how far off (positive: the radio tunes high), ppm, and on what. */
export type ClockReading = { at: number; ppm: number; on: "dab" | "gsm" };

/** Readings kept per radio. */
export const CLOCK_KEPT = 12;

/** What a capture says about the radio's clock, or null. A DAB ensemble that gave its FIC sits on its block's centre,
 *  and a GSM cell whose synchronisation burst decoded sits on its 200 kHz raster, both to a small fraction of a ppm
 *  (DAB's transmitters are synchronised, base stations keep 0.05 ppm). A radio whose crystal is off by e hears a signal
 *  on f at f / (1 + e). */
export function clockReading(r: Pick<Identified, "dab" | "gsm" | "freq_hz" | "channel_hz">, at: number): ClockReading | null {
  if (r.freq_hz === null || r.channel_hz === null || r.freq_hz <= 0) return null;
  const on = (r.dab?.fibs_ok ?? 0) > 0 ? "dab" : (r.gsm?.sch_ok ?? 0) > 0 ? "gsm" : null;
  return on ? { at, ppm: (r.channel_hz / r.freq_hz - 1) * 1e6, on } : null;
}

/** The radio's clock error: the median of its readings, or null before the first. */
export function clockPpm(readings: readonly ClockReading[]): number | null {
  if (!readings.length) return null;
  const v = readings.map((r) => r.ppm).sort((a, b) => a - b);
  const m = v.length >> 1;
  return v.length % 2 ? v[m] : (v[m - 1] + v[m]) / 2;
}

/** The readings with a new one, the oldest dropped past CLOCK_KEPT. */
export const withReading = (readings: readonly ClockReading[], r: ClockReading): ClockReading[] => [...readings, r].slice(-CLOCK_KEPT);
