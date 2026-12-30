// The interference of a switching power supply. It turns its current on and off a million times a second or more, and
// what gets out is a comb: noise 50 to 300 kHz wide at every multiple of that frequency, up to hundreds of MHz. Each tooth
// alone looks like something that transmits and passes for OFDM, a run of packets or a strange FM station. All of them
// together stand on multiples of one frequency, which nothing that transmits does. The HackRF One has such a supply inside
// (2.0-2.5 MHz by its data sheet), so the comb comes along wherever it goes; a charger next to a radio does the same.
import type { Emitter } from "./inventory.ts";

export type Comb = {
  /** What the supply runs at. */
  hz: number;
  /** The teeth from the first to the last one heard, by which multiple they are, and how many of them were. */
  from: number;
  to: number;
  heard: number;
};

/** Looks alone gave these: no decoder read anything there. */
const LOOKS = new Set(["unknown", "ofdm", "tdma_bursts", "fm_wide", "fsk_packets", "fsk_continuous", "psk_packets", "psk_continuous"]);

/** How wide a tooth is, Hz. */
const NARROWEST = 40e3;
const WIDEST = 350e3;
/** How far a tooth's measured middle lies from its place, Hz: noise has no middle to speak of. */
const OFF = 45e3;
/** Below, teeth stand too close together to tell them from anything else; few supplies run faster. */
const SLOWEST = 1e6;
const FASTEST = 3.5e6;
/** Where teeth are looked for: higher up a small error of the supply's frequency moves them by a whole step. */
const TOP = 250e6;
const FEWEST = 10;
/** The logarithm of the chance that signals strewn at random make a comb as good. The best of 14 000 frequencies tried on
 *  real scans with every signal moved at random reaches -7; the HackRF's own supply reached -16. */
const CHANCE = -9;

/** Logarithm (base 10) of the chance of `k` hits or more in `n` tries of probability `p`. */
function chance(k: number, n: number, p: number): number {
  // the terms fall fast above the mean, so the first ones are the sum
  let term = 1;
  for (let i = 0; i < k; i++) term *= ((n - i) / (i + 1)) * p;
  term *= (1 - p) ** (n - k);
  let sum = 0;
  for (let i = k; i <= n; i++) {
    sum += term;
    term *= ((n - i) / (i + 1)) * (p / (1 - p));
  }
  return Math.log10(Math.max(sum, 1e-300));
}

/** The comb that signals at `freqs` make, Hz; null when they make none. */
export function findComb(freqs: number[]): Comb | null {
  // pieces of one tooth count once
  const at: number[] = [];
  for (const f of freqs.filter((f) => f > 20e6 && f < TOP).sort((a, b) => a - b)) if (!at.length || f - at[at.length - 1] > 1.5 * OFF) at.push(f);
  if (at.length < FEWEST) return null;
  let best: Comb | null = null;
  let least = CHANCE;
  for (let hz = SLOWEST; hz < FASTEST; hz *= 1 + OFF / 2 / TOP) {
    // the best run of teeth: one heard counts for it, one missing against it. Plain numbers, as this is the busy loop
    let [from, prev, heard, score] = [0, 0, 0, 0];
    let [topFrom, topTo, topHeard, topScore] = [0, 0, 0, 0];
    for (const f of at) {
      const n = (f / hz + 0.5) | 0;
      const off = f - n * hz;
      if (off > OFF || off < -OFF || n === prev) continue;
      const kept = score - (n - prev - 1);
      if (kept > 0) {
        heard++;
        score = kept + 1;
      } else {
        from = n;
        heard = score = 1;
      }
      prev = n;
      if (score > topScore) {
        topFrom = from;
        topTo = n;
        topHeard = heard;
        topScore = score;
      }
    }
    if (topHeard < FEWEST) continue;
    const slots = topTo - topFrom + 1;
    const near = at.filter((f) => f > (topFrom - 0.5) * hz && f < (topTo + 0.5) * hz).length;
    const log = chance(topHeard, slots, Math.min(0.9, (near * 2 * OFF) / (slots * hz)));
    if (log < least) {
      least = log;
      best = { hz, from: topFrom, to: topTo, heard: topHeard };
    }
  }
  if (!best) return null;
  // the frequency that fits its teeth best
  let [up, down] = [0, 0];
  for (const f of at) {
    const n = Math.round(f / best.hz);
    if (n < best.from || n > best.to || Math.abs(f - n * best.hz) > OFF) continue;
    up += n * f;
    down += n * n;
  }
  return { ...best, hz: up / down };
}

/** Which tooth of the comb a signal at `f` is; null when it is none. */
export function toothAt(comb: Comb | null, f: number): number | null {
  if (!comb) return null;
  const n = Math.round(f / comb.hz);
  // one or two beyond the last one heard still fit
  return n >= comb.from - 2 && n <= comb.to + 2 && Math.abs(f - n * comb.hz) <= OFF ? n : null;
}

const placeOf = (e: Emitter) => e.identity?.freqHz ?? e.freq;

/** Whether a signal may be a tooth: a capture showed it, as wide as one, and no decoder nor the user knows what it is. */
export function mayBeTooth(e: Emitter): boolean {
  const i = e.identity;
  if (!i || !LOOKS.has(i.class) || e.label || e.kind === "bursts") return false;
  const width = i.widthHz ?? e.freqHi - e.freqLo;
  return width >= NARROWEST && width <= WIDEST;
}

const combs = new Map<string, { key: string; comb: Comb | null }>();

/** The comb in what a radio heard. Looked for again only when what might be its teeth has changed. */
export function combOf(radio: string, emitters: Iterable<Emitter>): Comb | null {
  const at = [...emitters].filter((e) => e.radios.includes(radio) && mayBeTooth(e)).map((e) => Math.round(placeOf(e)));
  const key = at.join();
  const last = combs.get(radio);
  if (last?.key === key) return last.comb;
  const comb = findComb(at);
  combs.set(radio, { key, comb });
  return comb;
}

/** Which tooth of `comb` an emitter is. */
export const toothOf = (comb: Comb | null, e: Emitter | undefined): number | null => (e && mayBeTooth(e) ? toothAt(comb, placeOf(e)) : null);
