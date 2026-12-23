// How far a radio's clock is off, measured on transmitters whose frequency is known exactly, and how tuning makes up
// for it.
import type { Identified } from "./radio/protocol.ts";

/** One measurement: when, how far off (positive: the radio tunes high), ppm, and on what. Always the radio's own error,
 *  whatever correction it was tuned with. */
export type ClockReading = { at: number; ppm: number; on: "dab" | "gsm" };

/** Readings kept per radio. */
export const CLOCK_KEPT = 12;

/** What a capture says about the radio's clock, or null. A DAB ensemble that gave its FIC sits on its block's centre,
 *  and a GSM cell whose synchronisation burst decoded sits on its 200 kHz raster, both to a small fraction of a ppm
 *  (DAB's transmitters are synchronised, base stations keep 0.05 ppm). A radio whose crystal is off by e hears a signal
 *  on f at f / (1 + e). `ppm`: the correction the capture was tuned with (radioHz); what is left over is added to it,
 *  so a corrected radio keeps measuring its whole error rather than drifting towards zero. */
export function clockReading(r: Pick<Identified, "dab" | "gsm" | "freq_hz" | "channel_hz">, at: number, ppm = 0): ClockReading | null {
  if (r.freq_hz === null || r.channel_hz === null || r.freq_hz <= 0) return null;
  const on = (r.dab?.fibs_ok ?? 0) > 0 ? "dab" : (r.gsm?.sch_ok ?? 0) > 0 ? "gsm" : null;
  return on ? { at, ppm: (r.channel_hz / radioHz(r.freq_hz, ppm) - 1) * 1e6, on } : null;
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

// A radio whose crystal is off by e ppm does everything on its own scale, e ppm from the true one: asked for f it tunes
// to f (1 + e), and its sample rate, so the offsets in its samples, are as far off. Asked for f / (1 + e) it tunes to f,
// and whatever it says about its frequencies, times (1 + e), is true. The workers convert there, between the radio and
// everything else, so the sweep, the detector, the decoders and the app all count in true hertz, and signals that two
// radios found meet on one frequency. At 0 nothing changes, to the last bit of what goes to the radio.

/** What to ask a radio `ppm` off for, to be at `hz`. */
export const radioHz = (hz: number, ppm: number): number => (ppm ? hz / (1 + ppm * 1e-6) : hz);

/** Where a radio `ppm` off really is when it says `hz`. */
export const trueHz = (hz: number, ppm: number): number => (ppm ? hz * (1 + ppm * 1e-6) : hz);
