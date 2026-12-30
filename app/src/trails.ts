// Meteors of a visit, counted by the echoes of a radar that is too far away to be heard itself (dsp/src/trails.rs). Which
// carrier that is depends on where the listener is: region.ts.
import type { TrailsNews } from "./radio/protocol.ts";

/** Frequencies in a column of the strip that comes with the news, how far they reach, and how long a column is. */
export const TRAILS_ROWS = 112;
export const TRAILS_SPAN_HZ = 7000;
export const TRAILS_COLUMN_S = 0.064;
/** A minute of it is on screen. */
export const TRAILS_COLUMNS = Math.round(60 / TRAILS_COLUMN_S);

/** A meteor's echo; `at` in ms since the epoch, `db` over the noise in 23 Hz. */
export type Echo = { at: number; for_s: number; hz: number; db: number };

/** One hour by the clock: `at` its beginning, `heard_s` how long the radio listened in it, `long` how many of the echoes
 *  were of bigger meteors. */
export type EchoHour = { at: number; heard_s: number; echoes: number; long: number };

/** `hours` by time, `latest` the last echoes, the latest first. */
export type TrailsHeard = { hz: number; hours: EchoHour[]; latest: Echo[] };

const HOUR_MS = 3_600_000;
/** An echo as long as this is of a trail so dense that it reflects like metal. */
export const LONG_S = 1;
const KEEP = 200;
/** A month of nights. */
const KEEP_HOURS = 24 * 31;
/** Less listening than this says nothing about an hour. */
const ENOUGH_S = 300;

const hourOf = (t: number) => Math.floor(t / HOUR_MS) * HOUR_MS;

/** Adds what `heard_s` more seconds of listening gave. `at`: when a second of the stream was, ms since the epoch. */
export function addTrails(old: TrailsHeard | undefined, hz: number, news: TrailsNews, heard_s: number, now: number, at: (s: number) => number): TrailsHeard {
  const hours = new Map((old?.hours ?? []).map((h) => [h.at, { ...h }]));
  const hour = (t: number) => {
    const k = hourOf(t);
    let h = hours.get(k);
    if (!h) hours.set(k, (h = { at: k, heard_s: 0, echoes: 0, long: 0 }));
    return h;
  };
  if (heard_s > 0) hour(now).heard_s += heard_s;
  let latest = old?.latest ?? [];
  const count = (e: Echo, n: 1 | -1) => {
    const h = hour(e.at);
    h.echoes += n;
    if (e.for_s >= LONG_S) h.long += n;
  };
  const gone = new Set(news.gone.map(at));
  for (const e of latest) if (gone.has(e.at)) count(e, -1);
  latest = latest.filter((e) => !gone.has(e.at));
  for (const { at_s, ...e } of news.echoes) {
    const echo = { ...e, at: at(at_s) };
    count(echo, 1);
    latest = [echo, ...latest];
  }
  return { hz, hours: [...hours.values()].sort((a, b) => a.at - b.at).slice(-KEEP_HOURS), latest: latest.sort((a, b) => b.at - a.at).slice(0, KEEP) };
}

/** The same visit in two places: of an hour, whichever listened longer. */
export function joinTrails(a: TrailsHeard, b: TrailsHeard): TrailsHeard {
  const hours = new Map(a.hours.map((h) => [h.at, h]));
  for (const h of b.hours) if ((hours.get(h.at)?.heard_s ?? -1) < h.heard_s) hours.set(h.at, h);
  const latest = new Map([...a.latest, ...b.latest].map((e) => [e.at, e]));
  return { hz: a.hz, hours: [...hours.values()].sort((x, y) => x.at - y.at).slice(-KEEP_HOURS), latest: [...latest.values()].sort((x, y) => y.at - x.at).slice(0, KEEP) };
}

export const echoesIn = (t: TrailsHeard | undefined): number => t?.hours.reduce((n, h) => n + h.echoes, 0) ?? 0;

/** Echoes an hour, for hours that were only partly listened to as well; null where that says nothing. */
export const rateOf = (h: EchoHour): number | null => (h.heard_s < ENOUGH_S ? null : (h.echoes * 3600) / h.heard_s);

/** The last `n` hours up to the last one with anything to say, those without listening among them. None if there aren't two
 *  to compare. */
export function hoursShown(t: TrailsHeard, n = 24): { at: number; hour: EchoHour | null }[] {
  const known = t.hours.filter((h) => rateOf(h) !== null);
  const last = known.at(-1)?.at;
  if (last === undefined) return [];
  const from = Math.max(known[0].at, last - (n - 1) * HOUR_MS);
  const of = new Map(known.map((h) => [h.at, h]));
  const out = Array.from({ length: (last - from) / HOUR_MS + 1 }, (_, i) => ({ at: from + i * HOUR_MS, hour: of.get(from + i * HOUR_MS) ?? null }));
  return out.filter((h) => h.hour).length < 2 ? [] : out;
}

/** The strip with new columns at its end, a minute at most. */
export function longer(strip: Uint8Array, more: Uint8Array): Uint8Array {
  const most = TRAILS_COLUMNS * TRAILS_ROWS;
  const all = new Uint8Array(strip.length + more.length);
  all.set(strip);
  all.set(more, strip.length);
  return all.length > most ? all.slice(all.length - most) : all;
}
