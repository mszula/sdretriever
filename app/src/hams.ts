// Radio amateurs heard in a visit in FT8, FT4, JS8 and WSPR (dsp/src/hams.rs). Only from the monitor: a transmission lasts for
// 13 s, 5 s or two minutes, longer than the captures of recognition.
import { num } from "./i18n.ts";
import type { HamsSummary } from "./radio/protocol.ts";
import { nearest, reaches, type Range } from "./radio/spec.ts";

/** Where they meet on each band, FT8, FT4, JS8 and WSPR (the dials in ft8.rs, js8.rs and wspr.rs), by its wavelength in
 *  metres. */
const BANDS: [metres: number, ...dials: number[]][] = [
  [2190, 136e3], [630, 474.2e3], [160, 1836.6e3, 1840e3, 1842e3], [80, 3568.6e3, 3573e3, 3575e3, 3578e3], [60, 5357e3],
  [40, 7038.6e3, 7047.5e3, 7074e3, 7078e3], [30, 10_130e3, 10_136e3, 10_138.7e3, 10_140e3], [20, 14_074e3, 14_078e3, 14_080e3, 14_095.6e3],
  [17, 18_100e3, 18_104e3, 18_104.6e3], [15, 21_074e3, 21_078e3, 21_094.6e3, 21_140e3], [12, 24_915e3, 24_919e3, 24_922e3, 24_924.6e3],
  [10, 28_074e3, 28_078e3, 28_124.6e3, 28_180e3], [6, 50.293e6, 50.313e6, 50.318e6, 50.323e6], [4, 70.091e6, 70.154e6],
  [2, 144.17e6, 144.174e6, 144.178e6, 144.489e6], [0.7, 432.174e6, 432.3e6], [0.23, 1296.174e6, 1296.5e6],
];

/** The frequencies to ask a radio about, the busiest band's first. */
export const HAMS_HZ = [14_074e3, ...BANDS.flatMap(([, ...dials]) => dials)];

/** Where a radio has its DC spike out of the way. */
const BESIDE_HZ = 100e3;
/** Modes further apart than this would leave a narrow radio's stream so: it tunes between them, a bit off the
 *  middle, where the mirror image of one would be on the other. */
const WIDE_HZ = 100e3;
const OFF_MIDDLE_HZ = 10e3;

const tuning = (dials: number[]) => {
  const [lo, hi] = [Math.min(...dials), Math.max(...dials)];
  return hi - lo > WIDE_HZ ? (lo + hi) / 2 + OFF_MIDDLE_HZ : hi + BESIDE_HZ;
};

/** Where a monitor tunes in turn, a stop for each band, 20 m first: it is open somewhere at most hours. */
export function hamsStops(r: Range): number[] {
  const far = (hz: number) => Math.abs(Math.log(hz / HAMS_HZ[0]));
  return BANDS.filter(([, ...dials]) => dials.some((hz) => reaches(r, hz)))
    .map(([, ...dials]) => nearest(r, tuning(dials)))
    .sort((a, b) => far(a) - far(b));
}

/** "20 m", "70 cm": the band of a frequency. */
export function bandName(hz: number): string {
  const far = ([, ...dials]: (typeof BANDS)[number]) => Math.min(...dials.map((d) => Math.abs(Math.log(d / hz))));
  const [metres] = BANDS.reduce((a, b) => (far(b) < far(a) ? b : a));
  return metres < 1 ? `${num(metres * 100)} cm` : `${num(metres)} m`;
}

const SLOT_MS = 120_000;
/** WSPR sends from the first second of an even minute for 111 s, and is read 4 s after its end. What is left is for the
 *  radio to be on the next band when the next minute begins. */
const READ_MS = 118_000;
/** What began this much before the stream is still read. */
const LATE_MS = 2_000;

/** Seconds until the next even minute. */
export const evenMinuteIn = (now: number): number => (SLOT_MS - (now % SLOT_MS)) / 1000;

/** Whether a band had its turn: one whole transmission of WSPR, which is several of the others. */
export function hadItsTurn(startedAt: number, now: number): boolean {
  const slot = Math.floor(now / SLOT_MS) * SLOT_MS;
  return now - slot >= READ_MS && startedAt <= slot + LATE_MS;
}

/** Times in ms since the epoch. */
export type HamStation = {
  call: string;
  mode: "ft8" | "ft4" | "js8" | "wspr";
  /** Where it was heard last. */
  hz: number;
  /** Against the noise in 2500 Hz, as amateurs give it. */
  db: number;
  /** Maidenhead, four or six characters. */
  locator: string | null;
  /** dBm. */
  power: number | null;
  /** The last message in FT8, FT4 or JS8. */
  text: string | null;
  first: number;
  last: number;
};

const KEEP = 1000;

/** Two lists as one, the latest first. */
export function joinHams(old: HamStation[], now: HamStation[]): HamStation[] {
  const all = new Map(old.map((s) => [s.call, s]));
  for (const s of now) {
    const o = all.get(s.call);
    const [a, b] = o && o.last > s.last ? [s, o] : [o, s];
    all.set(s.call, { ...b, locator: b.locator ?? a?.locator ?? null, power: b.power ?? a?.power ?? null, first: Math.min(b.first, a?.first ?? b.first) });
  }
  return [...all.values()].sort((a, b) => b.last - a.last).slice(0, KEEP);
}

/** Adds what a stream that began at `startedAt` gave so far; the rest may be there already. */
export function addHams(old: HamStation[] | undefined, now: HamsSummary, startedAt: number): HamStation[] {
  const ms = (t: number) => Math.round(startedAt + t * 1000);
  return joinHams(old ?? [], now.stations.map((s) => ({
    call: s.call, mode: s.mode, hz: s.dial_hz, db: Math.round(s.db), locator: s.locator, power: s.power_dbm, text: s.text, first: ms(s.first_s), last: ms(s.last_s),
  })));
}

/** The middle of a locator's square. */
export function locatorPlace(locator: string): { lat: number; lon: number } | null {
  const m = /^([A-R])([A-R])(\d)(\d)(?:([A-X])([A-X]))?$/i.exec(locator);
  if (!m) return null;
  const n = (c: string) => c.toUpperCase().charCodeAt(0) - 65;
  const [x, y] = m[5] ? [(n(m[5]) + 0.5) / 12, (n(m[6]) + 0.5) / 24] : [1, 0.5];
  return { lon: n(m[1]) * 20 + Number(m[3]) * 2 + x - 180, lat: n(m[2]) * 10 + Number(m[4]) + y - 90 };
}

/** dBm as watts: "5 W", "200 mW". Amateurs round to a digit. */
export function watts(dbm: number): string {
  const w = Number((10 ** (dbm / 10 - 3)).toPrecision(1));
  return w >= 1 ? `${num(w)} W` : `${num(w * 1000)} mW`;
}
