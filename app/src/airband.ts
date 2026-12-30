// The whole airband at once (dsp/src/airband.rs): where to tune for it, and the channels somebody spoke on in a visit.
import type { AirHeard, ListenSettings } from "./radio/protocol.ts";

/** Where aircraft talk with the ground, in AM all over the world. */
export const AIRBAND = { loHz: 118e6, hiHz: 137e6, hz: 127.5e6, widthHz: 19e6 };

/** The stream that holds it: tuned between two channels, where the radio's DC spike is in nobody's way. The baseband
 *  filter is as wide as the stream, or the ends of the band would be lost. */
export const AIRBAND_STREAM = { fs: 20e6, centerHz: 127.504e6, filterHz: 20e6 };

/** A channel somebody spoke on. Times in ms since the epoch. */
export type AirChannel = {
  hz: number;
  /** Transmissions heard, and how long they were together. */
  count: number;
  seconds: number;
  /** The last one's carrier over the noise. */
  db: number;
  /** Someone talks there all the time: weather, information for an airport. */
  steady?: boolean;
  /** The user does not want it played. */
  skip?: boolean;
  first: number;
  last: number;
};

/** Settings for listening to all of it but the channels that the user skips. */
export const airSettings = (channels: AirChannel[]): ListenSettings => ({
  mode: "air",
  bandwidthHz: AIRBAND.widthHz,
  squelch: "off",
  squelchDb: -50,
  skip: channels.filter((c) => c.skip).map((c) => c.hz),
});

const byFreq = (a: AirChannel, b: AirChannel) => a.hz - b.hz;

/** Adds what was heard until `now`. */
export function addAir(old: AirChannel[], heard: AirHeard[], now: number): AirChannel[] {
  const by = new Map(old.map((c) => [c.hz, c]));
  for (const h of heard) {
    const c = by.get(h.hz);
    by.set(h.hz, {
      ...c,
      hz: h.hz,
      count: (c?.count ?? 0) + 1,
      seconds: (c?.seconds ?? 0) + h.seconds,
      db: h.db,
      // one long transmission does not make a channel that never stops
      ...((h.steady || c?.steady) && { steady: true }),
      first: c?.first ?? now,
      last: now,
    });
  }
  return [...by.values()].sort(byFreq);
}

/** With the channel at `hz` skipped; the first transmission on it may not have ended yet. */
export function skipAir(old: AirChannel[], hz: number, now: number): AirChannel[] {
  const c = old.find((x) => x.hz === hz) ?? { hz, count: 0, seconds: 0, db: 0, first: now, last: now };
  return [...old.filter((x) => x.hz !== hz), { ...c, skip: true }].sort(byFreq);
}

/** The same visit here and in a copy of it. */
export function joinAir(here: AirChannel[], copy: AirChannel[]): AirChannel[] {
  const by = new Map(here.map((c) => [c.hz, c]));
  for (const c of copy) {
    const h = by.get(c.hz);
    if (!h) {
      by.set(c.hz, c);
      continue;
    }
    const later = c.last > h.last ? c : h;
    const { skip: _, ...rest } = later;
    by.set(c.hz, { ...rest, ...((h.steady || c.steady) && { steady: true }), ...(h.skip && { skip: true }), count: Math.max(h.count, c.count), seconds: Math.max(h.seconds, c.seconds), first: Math.min(h.first, c.first) });
  }
  return [...by.values()].sort(byFreq);
}
