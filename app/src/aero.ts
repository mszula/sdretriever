// What satellites send to aircraft in a visit: ACARS over oceans by Inmarsat's Classic Aero (dsp/src/aero.rs). Only from
// the monitor: a channel is found over a few frames of 2 s, longer than the captures of recognition.
import { num } from "./i18n.ts";
import type { AcarsMessage, AeroSummary } from "./radio/protocol.ts";
import type { Range } from "./radio/spec.ts";
import { stopsOver } from "./radio/stops.ts";

/** Where the channels of the satellites have mostly been, the slow ones and the fast ones. Only a hint of where to tune:
 *  the decoder looks for them in the whole stream, by what they look like. */
const HINTS: [lo: number, hi: number][] = [[1544.98e6, 1545.24e6], [1545.98e6, 1546.22e6]];
/** All that these satellites may send on (RANGE in aero.rs), for a recording of something else than the above. */
const BAND: [lo: number, hi: number][] = [[1525e6, 1559e6]];
/** A frequency to ask a radio about. */
export const AERO_HZ = 1545.1e6;

/** A monitor goes on to the next stop after this long without a channel. */
export const AERO_QUIET_S = 45;

/** Where a monitor tunes in turn, for a radio that takes in `widthHz`. */
export function aeroStops(r: Range, widthHz = Number.POSITIVE_INFINITY): number[] {
  const stops = stopsOver(HINTS, r, widthHz, AERO_HZ);
  return stops.length ? stops : stopsOver(BAND, r, widthHz, AERO_HZ);
}

/** Times in ms since the epoch. */
export type AeroPlane = {
  icao: string;
  reg: string | null;
  /** The ground station it talks to. */
  station: number;
  first: number;
  last: number;
};
export type AeroHeard = {
  /** Where the satellite stands over the equator, degrees east; null when it wasn't certain which one it was. */
  satellite: number | null;
  stations: { id: number; name: string | null; channels: number[]; last: number }[];
  aircraft: AeroPlane[];
  /** The last KEEP. */
  messages: { at: number; channelHz: number; acars: AcarsMessage["acars"] }[];
};

const KEEP = 100;
/** Channels are 2.5 kHz apart or more, and the same one measures a little different each time. */
const SAME_HZ = 1.2e3;

export const aeroName = (a: Pick<AeroPlane, "icao" | "reg">): string => a.reg ?? `ICAO ${a.icao.toUpperCase()}`;

/** The place of a satellite as people name it: 54° W. */
export const satelliteAt = (deg: number): string => `${num(Math.abs(deg), Number.isInteger(deg) ? 0 : 1)}° ${deg < 0 ? "W" : "E"}`;

/** Two lists as one, the latest first; `join` gets the earlier state of a thing and the later one. */
function merged<T extends { last: number }>(a: T[], b: T[], key: (x: T) => string | number, join: (old: T, now: T) => T): T[] {
  const out = new Map(a.map((x) => [key(x), x]));
  for (const x of b) {
    const o = out.get(key(x));
    out.set(key(x), !o ? x : o.last <= x.last ? join(o, x) : join(x, o));
  }
  return [...out.values()].sort((x, y) => y.last - x.last);
}

const lastWord = (h: AeroHeard) => Math.max(0, ...h.stations.map((s) => s.last), ...h.aircraft.map((a) => a.last));

/** What two lists know, as one. */
export function joinAero(a: AeroHeard, b: AeroHeard): AeroHeard {
  const [old, now] = lastWord(a) <= lastWord(b) ? [a, b] : [b, a];
  const messages = new Map([...old.messages, ...now.messages].map((m) => [`${m.at}|${m.acars.reg}|${m.acars.block_id}|${m.acars.text}`, m]));
  return {
    satellite: now.satellite ?? old.satellite,
    stations: merged(old.stations, now.stations, (s) => s.id, (o, n) => ({
      ...n,
      name: n.name ?? o.name,
      channels: [...n.channels, ...o.channels.filter((hz) => !n.channels.some((x) => Math.abs(x - hz) < SAME_HZ))].sort((x, y) => x - y),
    })),
    aircraft: merged(old.aircraft, now.aircraft, (p) => p.icao, (o, n) => ({ ...n, reg: n.reg ?? o.reg, first: Math.min(o.first, n.first) })),
    messages: [...messages.values()].sort((x, y) => x.at - y.at).slice(-KEEP),
  };
}

/** Adds what a stream that began at `startedAt` gave so far; the rest may be there already. `fresh`: aircraft whose
 *  registration is new. The address comes a few seconds before it, with the first piece of a message. */
export function addAero(old: AeroHeard | undefined, now: AeroSummary, startedAt: number): { heard: AeroHeard; fresh: AeroPlane[] } {
  const ms = (t: number) => Math.round(startedAt + t * 1000);
  const heard = joinAero(old ?? { satellite: null, stations: [], aircraft: [], messages: [] }, {
    satellite: now.satellite_deg,
    stations: now.stations.map((s) => ({ id: s.id, name: s.name, channels: s.channels_hz, last: ms(s.last_s) })),
    aircraft: now.aircraft.map((a) => ({ icao: a.icao, reg: a.reg, station: a.station, first: ms(a.last_s), last: ms(a.last_s) })),
    messages: now.messages.map((m) => ({ at: ms(m.t), channelHz: m.channel_hz, acars: m.acars })),
  });
  const known = new Set(old?.aircraft.filter((a) => a.reg !== null).map((a) => a.icao));
  return { heard, fresh: heard.aircraft.filter((a) => a.reg !== null && !known.has(a.icao)) };
}
