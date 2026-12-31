// DVB-S and DVB-S2 behind the app's plans: how a carrier is captured and watched. It can have any symbol rate and stand
// on any frequency: amateurs' television on the ham bands and over a satellite, the space station's, or what the
// converter of a satellite dish puts out. Only dsp/src/dvbs.rs says that a signal is one.
import type { DetectedSignal, TvSystem } from "./radio/protocol.ts";
import type { Feature } from "./radio/spec.ts";

/** One of the two, which may be on any frequency, unlike a TV channel. */
export const isDvbs = (system: TvSystem): boolean => system.startsWith("dvbs:");

/** The rate that the slowest of the radios streams, and the widest carrier that fits in it with a little room. */
const SLOW_FS = 2_400_000;
export const SLOW_MAX_HZ = 1.95e6;
const FASTER_FS = [4e6, 6e6, 8e6, 10e6, 12.5e6, 16e6, 20e6];

/** What a radio has to be able to do to show a carrier of this width live. */
export const dvbsFeature = (widthHz: number): Feature => (widthHz <= SLOW_MAX_HZ ? "dvbs" : "tv");

/** The rate to watch it at: the lowest that holds it, as every sample costs time. */
export const dvbsRate = (widthHz: number): number => (widthHz <= SLOW_MAX_HZ ? SLOW_FS : (FASTER_FS.find((fs) => fs >= 1.2 * widthHz) ?? 20e6));

/** A capture of one carrier, long enough for the names of its programmes, which come round every two seconds at most and
 *  mostly more often. `narrow`: the radio's own way with narrow signals. */
export function dvbsCapture(widthHz: number, narrow: { sampleRate: number; seconds: number }): { sampleRate: number; seconds: number } {
  if (widthHz <= 0.85 * narrow.sampleRate) return { sampleRate: narrow.sampleRate, seconds: narrow.seconds };
  return widthHz <= 6.4e6 ? { sampleRate: 8e6, seconds: 1 } : { sampleRate: 20e6, seconds: 0.5 };
}

/** Where such carriers are likely, MHz: the amateurs' 70, 23 and 13 cm (the space station's among them), and what comes
 *  from a satellite dish, with the amateurs' satellite below the rest. */
const PLACES: [number, number][] = [[430, 440], [741, 750], [950, 2150], [2300, 2450]];

/** Worth a capture by a radio that takes in little more than 2 MHz, though wider than its other targets. */
export function mayBeDvbs(s: Pick<DetectedSignal, "freq" | "freq_lo" | "freq_hi" | "kind">): boolean {
  const mhz = s.freq / 1e6;
  return s.kind === "continuous" && s.freq_hi - s.freq_lo <= SLOW_MAX_HZ && PLACES.some(([lo, hi]) => mhz >= lo && mhz <= hi);
}
