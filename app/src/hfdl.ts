// HFDL heard in a visit: aircraft over oceans and poles, and the ground stations they talk to on short waves
// (dsp/src/hfdl.rs). Mostly from the monitor: a burst is longer than the captures of recognition.
import type { HfdlSummary, AcarsMessage } from "./radio/protocol.ts";
import { reaches, type Range } from "./radio/spec.ts";

/** Around here the waves carry far by day and by night. */
export const HFDL_HZ = 8.9e6;

/** Where aircraft have short waves to themselves, all over the world (BANDS in hfdl.rs). */
const BANDS: [lo: number, hi: number][] = [
  [2.85e6, 3.155e6], [3.4e6, 3.5e6], [4.65e6, 4.75e6], [5.45e6, 5.73e6], [6.525e6, 6.765e6], [8.815e6, 9.04e6],
  [10.005e6, 10.1e6], [11.175e6, 11.4e6], [13.2e6, 13.36e6], [15.01e6, 15.1e6], [17.9e6, 18.03e6], [21.924e6, 22e6],
];

/** What the decoder takes of a stream of 2 MS/s. */
const TAKES_HZ = 1.8e6;
/** This far from a channel the radio's DC spike is out of its way. */
const CLEAR_HZ = 300e3;

/** A monitor goes on to the next stop after this long without a word: every station repeats itself every 32 s on each of
 *  its frequencies. */
export const HFDL_QUIET_S = 40;

/** Where a monitor tunes in turn, for a radio that takes in `widthHz`: as many bands at a stop as fit, the stop most
 *  likely to have something first. */
export function hfdlStops(r: Range, widthHz = Number.POSITIVE_INFINITY): number[] {
  const width = Math.min(TAKES_HZ, widthHz);
  const stops: [number, number][][] = [];
  for (const [lo, hi] of BANDS) {
    const b: [number, number] = [Math.max(lo, r.minHz), Math.min(hi, r.maxHz)];
    if (b[1] <= b[0] || !reaches(r, b[0])) continue;
    const last = stops.at(-1);
    if (last && b[1] - last[0][0] <= width) last.push(b);
    else stops.push([b]);
  }
  const far = (hz: number) => Math.abs(Math.log(hz / HFDL_HZ));
  return stops.map((s) => centre(s, r, width)).sort((a, b) => far(a) - far(b));
}

/** Where to tune to take in all of `bands`, away from them if it can be. */
function centre(bands: [number, number][], r: Range, width: number): number {
  const [lo, hi] = [bands[0][0], bands.at(-1)![1]];
  const middle = (lo + hi) / 2;
  const clear = (hz: number) => Math.min(CLEAR_HZ, ...bands.map(([a, b]) => Math.max(a - hz, hz - b, 0)));
  let best = middle;
  for (let hz = Math.ceil(Math.max(hi - width / 2, r.minHz) / 10e3) * 10e3; hz <= Math.min(lo + width / 2, r.maxHz); hz += 10e3) {
    const more = clear(hz) - clear(best);
    if (more > 0 || (more === 0 && Math.abs(hz - middle) < Math.abs(best - middle))) best = hz;
  }
  return best;
}

/** Times in ms since the epoch. */
export type HfdlPlane = {
  icao: string | null;
  flight: string | null;
  reg: string | null;
  lat: number | null;
  lon: number | null;
  /** When it was there. */
  there: number | null;
  /** The ground station it talks to. */
  station: number;
  first: number;
  last: number;
};
export type HfdlHeard = {
  bursts: number;
  stations: { id: number; name: string | null; channels: number[]; last: number }[];
  aircraft: HfdlPlane[];
  /** The last KEEP. */
  messages: { at: number; channelHz: number; acars: AcarsMessage["acars"] }[];
};

const KEEP = 100;
const DAY_MS = 86_400_000;

type Known = Pick<HfdlPlane, "icao" | "flight" | "reg">;
const agree = (a: string | null, b: string | null): boolean | null => (a && b ? a === b : null);
/** The address and the registration are the aircraft's own; a flight's name passes to another one. */
export const samePlane = (a: Known, b: Known): boolean => agree(a.icao, b.icao) ?? agree(a.reg, b.reg) ?? agree(a.flight, b.flight) ?? false;

export const planeName = (a: Known): string => a.flight ?? a.reg ?? (a.icao ? `ICAO ${a.icao.toUpperCase()}` : "");

/** A second of a UTC day as the latest such moment that is not after `at`, give or take a clock. */
function moment(second: number, at: number): number {
  const day = Math.floor(at / DAY_MS) * DAY_MS;
  const t = day + second * 1000;
  return t > at + 60_000 ? t - DAY_MS : t;
}

/** Adds what a stream that began at `startedAt` gave so far, `bursts` of it new; the rest may be there already.
 *  `fresh`: aircraft that are new, or named their flight for the first time. */
export function addHfdl(old: HfdlHeard | undefined, now: HfdlSummary, startedAt: number, bursts: number): { heard: HfdlHeard; fresh: HfdlPlane[] } {
  const ms = (t: number) => startedAt + t * 1000;
  const stations = new Map((old?.stations ?? []).map((s) => [s.id, s]));
  for (const s of now.stations) {
    const o = stations.get(s.id);
    const channels = [...new Set([...(o?.channels ?? []), ...s.channels_hz])].sort((a, b) => a - b);
    stations.set(s.id, { id: s.id, name: s.name ?? o?.name ?? null, channels, last: Math.max(o?.last ?? 0, ms(s.last_s)) });
  }
  let aircraft = [...(old?.aircraft ?? [])];
  const fresh: HfdlPlane[] = [];
  for (const a of now.aircraft) {
    // two so far may turn out to be one
    const before = aircraft.filter((x) => samePlane(x, a));
    const known = <K extends keyof HfdlPlane>(k: K) => before.find((x) => x[k] !== null)?.[k] ?? null;
    const last = Math.max(ms(a.last_s), ...before.map((x) => x.last));
    const there = a.lat === null || a.at_s === null ? null : moment(a.at_s, ms(a.last_s));
    const placed = there !== null && there >= (known("there") ?? 0);
    const plane: HfdlPlane = {
      icao: a.icao ?? known("icao"),
      flight: a.flight ?? known("flight"),
      reg: a.reg ?? known("reg"),
      lat: placed ? a.lat : known("lat"),
      lon: placed ? a.lon : known("lon"),
      there: placed ? there : known("there"),
      station: a.station,
      first: Math.min(ms(a.last_s), ...before.map((x) => x.first)),
      last,
    };
    if (!before.length || (plane.flight && !known("flight"))) fresh.push(plane);
    aircraft = [...aircraft.filter((x) => !before.includes(x)), plane];
  }
  const messages = [...(old?.messages ?? [])];
  for (const m of now.messages) {
    if (!messages.some((x) => x.at === ms(m.t) && x.acars.text === m.acars.text)) messages.push({ at: ms(m.t), channelHz: m.channel_hz, acars: m.acars });
  }
  return {
    heard: {
      bursts: (old?.bursts ?? 0) + bursts,
      stations: [...stations.values()].sort((a, b) => b.last - a.last),
      aircraft: aircraft.sort((a, b) => b.last - a.last),
      messages: messages.sort((a, b) => a.at - b.at).slice(-KEEP),
    },
    fresh,
  };
}
