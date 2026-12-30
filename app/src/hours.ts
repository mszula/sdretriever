// When something is on the air: how often the sweep heard it, hour by hour, out of the times it looked. A visit counts
// the looks (which part of the band, how many times), each signal the looks that heard it, so silence is told from
// nobody listening.

/** A part of the band looked at within an hour. `at`: when the hour began, ms since the epoch. */
export type Looks = { at: number; lo: number; hi: number; n: number };
/** The hours something was heard in: when each began, and in how many looks. */
export type HeardHours = [at: number, n: number][];
/** An hour of the visit: the share of the looks that heard it, 0–1; null when hardly anybody looked. */
export type HourShare = { at: number; share: number | null };

export const HOUR_MS = 3_600_000;
/** A week of listening without a break. */
export const KEEP_HOURS = 168;
/** Fewer looks than this (one comes every ten seconds) don't tell that something is silent. */
export const ENOUGH_LOOKS = 6;
/** An hour differs from the busiest one when it has less than half of its share, and by more than this: a detector misses
 *  a weak signal now and then, and a sensor that speaks once a minute is caught a few times an hour by chance. */
const MARGIN = 0.05;

export const hourOf = (t: number): number => Math.floor(t / HOUR_MS) * HOUR_MS;

/** One more look at `lo`–`hi`, Hz. */
export function addLook(looks: Looks[] | undefined, now: number, lo: number, hi: number): Looks[] {
  const at = hourOf(now);
  const all = looks ?? [];
  const same = all.find((l) => l.at === at && l.lo === lo && l.hi === hi);
  if (same) {
    same.n++;
    return all;
  }
  const out = [...all, { at, lo, hi, n: 1 }];
  const hours = [...new Set(out.map((l) => l.at))].sort((a, b) => a - b);
  const oldest = hours[hours.length - KEEP_HOURS] ?? 0;
  return out.filter((l) => l.at >= oldest);
}

/** Heard in one more look. */
export function addHeard(hours: HeardHours | undefined, now: number): HeardHours {
  const at = hourOf(now);
  const all = hours ?? [];
  const last = all.at(-1);
  if (last?.[0] === at) {
    last[1]++;
    return all;
  }
  return [...all, [at, 1] as [number, number]].slice(-KEEP_HOURS);
}

export const joinLooks = (here: Looks[], copy: Looks[]): Looks[] => {
  const by = new Map(here.map((l) => [`${l.at}|${l.lo}|${l.hi}`, l]));
  for (const l of copy) by.set(`${l.at}|${l.lo}|${l.hi}`, { ...l, n: Math.max(l.n, by.get(`${l.at}|${l.lo}|${l.hi}`)?.n ?? 0) });
  return [...by.values()].sort((a, b) => a.at - b.at);
};

export const joinHours = (here: HeardHours, copy: HeardHours): HeardHours => {
  const by = new Map(here);
  for (const [at, n] of copy) by.set(at, Math.max(n, by.get(at) ?? 0));
  return [...by].sort((a, b) => a[0] - b[0]);
};

/** The hours from the first look to the last, `most` at most, the latest ones. */
export function hoursOf(looks: Looks[] | undefined, most = 24): number[] {
  if (!looks?.length) return [];
  const last = Math.max(...looks.map((l) => l.at));
  const first = Math.max(Math.min(...looks.map((l) => l.at)), last - (most - 1) * HOUR_MS);
  return Array.from({ length: (last - first) / HOUR_MS + 1 }, (_, i) => first + i * HOUR_MS);
}

/** How much of each hour a signal at `freq` was heard. */
export function sharesOf(looks: Looks[], heard: HeardHours | undefined, freq: number, hours: number[]): HourShare[] {
  const by = new Map(heard);
  return hours.map((at) => {
    const n = looks.reduce((sum, l) => sum + (l.at === at && freq >= l.lo && freq <= l.hi ? l.n : 0), 0);
    return { at, share: n >= ENOUGH_LOOKS ? Math.min(1, (by.get(at) ?? 0) / n) : null };
  });
}

/** What the hours say: nothing yet (under two of them, or silent in all), much the same in each, or it comes and goes. */
export function rhythmOf(shares: HourShare[]): "short" | "steady" | "changing" {
  const known = shares.flatMap((s) => s.share ?? []);
  const most = Math.max(0, ...known);
  if (known.length < 2 || !most) return "short";
  return known.every((x) => x > 0 && (x >= most / 2 || most - x < MARGIN)) ? "steady" : "changing";
}
