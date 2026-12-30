// What an earlier visit heard and this one doesn't, and the other way round. Only what both looked for counts, and long
// enough: a signal out of the range of one of them was not missing there. And one that is there but not recognised yet
// is there.
import { hits } from "./emitter-index.ts";
import { ENOUGH_LOOKS, type Looks } from "./hours.ts";
import type { Emitter } from "./inventory.ts";

/** `known`: those worth naming; `all`: everything the sweep found. */
export type Side<E extends { emitter?: Emitter }> = { known: E[]; all: Emitter[]; looks?: Looks[] };
/** `gone`: only then, `fresh`: only now, by frequency; `both`: how many of those then are there now. */
export type Comparison<E> = { gone: E[]; fresh: E[]; both: number };

/** The number a station sends, where it does: another one on the same frequency is another station. */
function numberOf(e: Emitter): string | null {
  if (e.rds) return `pi${e.rds.pi}`;
  const eid = e.identity?.dab?.ensemble_id;
  return eid ? `eid${eid}` : null;
}

/** As the inventory tells a signal it knows: the strongest point of a wide one moves within its band. */
function same(a: Emitter, b: Emitter): boolean {
  if (!hits({ freq: a.freq, freq_lo: a.freqLo, freq_hi: a.freqHi }, b)) return false;
  const [x, y] = [numberOf(a), numberOf(b)];
  return !x || !y || x === y;
}

/** Whether a visit looked at `freq` long enough to say that nothing is there. One from before the looks were counted
 *  did between its lowest signal and its highest. */
function lookedAt({ all, looks }: Side<{ emitter?: Emitter }>): (freq: number) => boolean {
  if (looks?.length) return (freq) => looks.reduce((n, l) => n + (freq >= l.lo && freq <= l.hi ? l.n : 0), 0) >= ENOUGH_LOOKS;
  const lo = all.reduce((m, e) => Math.min(m, e.freq), Infinity);
  const hi = all.reduce((m, e) => Math.max(m, e.freq), 0);
  return (freq) => freq >= lo && freq <= hi;
}

/** Null when neither looked long enough at anything the other heard. */
export function compare<E extends { emitter?: Emitter }>(then: Side<E>, now: Side<E>): Comparison<E> | null {
  const [lookedThen, lookedNow] = [lookedAt(then), lookedAt(now)];
  const known = (side: Side<E>, looked: (freq: number) => boolean) => side.known.filter(({ emitter: e }) => e && looked(e.freq));
  const [old, young] = [known(then, lookedNow), known(now, lookedThen)];
  if (!old.length && !young.length) return null;
  const isIn = ({ emitter: e }: E, all: Emitter[]) => !!e && all.some((x) => same(e, x));
  const missing = (from: E[], all: Emitter[]) => from.filter((k) => !isIn(k, all)).sort((a, b) => a.emitter!.freq - b.emitter!.freq);
  return { gone: missing(old, now.all), fresh: missing(young, then.all), both: then.known.filter((k) => isIn(k, now.all)).length };
}
