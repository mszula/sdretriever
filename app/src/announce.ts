// Notifications by kind of signal: the user picks kinds, and hears of one when a decoder reads it after a time of silence.
// Only kinds that come and go are on offer. A mast or a broadcaster is there every day, and hearing it is no news.

export const COMING = [
  "adsb", "uat", "adsl", "fanet", "radiosonde", "meteor_lrpt", "ais", "dsc", "sarsat", "argos", "navtex", "safetynet", "eot", "v2x", "r09", "aprs", "dstar", "ysf", "m17", "sstv", "fm_voice", "ssb_voice", "lora", "fm_video",
];

/** A kind not read for this long is news again. */
export const NEWS_AGAIN_MS = 60 * 60_000;

/** The kinds picked, each with when it was last read, ms since the epoch (0: not yet). */
export type Picked = Record<string, number>;

/** What reading `kinds` changes: which of the picked ones are news, and the times from now on. */
export function readNow(picked: Picked, kinds: string[], now: number): { news: string[]; picked: Picked } {
  const mine = kinds.filter((k) => k in picked);
  if (!mine.length) return { news: [], picked };
  return { news: mine.filter((k) => now - picked[k] > NEWS_AGAIN_MS), picked: { ...picked, ...Object.fromEntries(mine.map((k) => [k, now])) } };
}

/** From storage, where an older version may have left kinds that are not on offer any more. */
export function readPicked(json: string | null): Picked {
  try {
    const p: unknown = JSON.parse(json ?? "{}");
    if (typeof p !== "object" || p === null) return {};
    return Object.fromEntries(Object.entries(p).filter(([k, at]) => COMING.includes(k) && typeof at === "number"));
  } catch {
    return {};
  }
}
