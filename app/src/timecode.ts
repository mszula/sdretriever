// The time signals of long waves heard in a visit: the stations that set radio-controlled clocks
// (dsp/src/timecode.rs, efr.rs). Only from the monitor: most of them spell the time over a whole minute, far longer
// than the captures of recognition.
import { locale } from "./i18n.ts";
import type { TimecodeReading, TimecodeSummary } from "./radio/protocol.ts";
import { nearest, type Range } from "./radio/spec.ts";

/** Where they transmit, Hz (CHANNELS in timecode.rs, STATIONS in efr.rs). */
export const TIMECODE_HZ = [40e3, 60e3, 77.5e3, 129.1e3, 135.6e3, 139e3, 162e3, 225e3];

/** One stream takes in all of them from here. The radio's DC spike and the mirror images of the stations and of
 *  broadcasters are then off their channels. An Airspy HF+ streaming at zero IF tunes no lower than 180 kHz, where the
 *  image of 198 kHz would fall on ALS162. */
const TUNE_HZ = 187.75e3;

export const timecodeTuning = (r: Range): number => nearest(r, TUNE_HZ);

const COUNTRY: Record<TimecodeReading["id"], string> = { DCF77: "DE", MSF: "GB", JJY: "JP", WWVB: "US", ALS162: "FR", "e-CzasPL": "PL", DCF49: "DE", DCF39: "DE", HGA22: "HU" };

/** Where a station is, in the interface language. */
export const stationCountry = (id: TimecodeReading["id"]): string => new Intl.DisplayNames([locale()], { type: "region" }).of(COUNTRY[id]) ?? COUNTRY[id];

/** The time a station gave last. `last`: when that was by the computer's clock, ms since the epoch. */
export type TimecodeHeard = TimecodeReading & { last: number };

/** JJY has two transmitters. */
export const stationKey = (s: Pick<TimecodeReading, "id" | "hz">): string => `${s.id}|${s.hz}`;

/** Adds what a stream that began at `startedAt` gave so far. */
export function addTimecode(old: TimecodeHeard[] | undefined, now: TimecodeSummary, startedAt: number): TimecodeHeard[] {
  const by = new Map((old ?? []).map((s) => [stationKey(s), s]));
  for (const { count: _, at_s, ...reading } of now.stations) by.set(stationKey(reading), { ...reading, last: Math.round(startedAt + at_s * 1000) });
  return [...by.values()].sort((a, b) => a.hz - b.hz);
}

/** The date and time on the station's own clock, `later` seconds after it gave one: "2 Dec 2026, 23:30:00". A second
 *  about to begin counts, or two stations a millisecond apart would show different ones. */
export function stationClock(s: Pick<TimecodeReading, "unix_s" | "offset_min">, later = 0): string {
  const t = (s.unix_s + s.offset_min * 60 + Math.floor(later + 0.05)) * 1000;
  return new Date(t).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "medium", timeZone: "UTC" });
}
