// Automatic gain of HackRF's sweep. Its hardware sweep cannot change the gain from step to step the way the RTL-SDR
// one does, and one gain for everything would follow the loudest transmitter around and deafen the rest. So there
// is the usual gain, raised until the noise of quiet steps fills a few levels of the converter, and lower ones
// (tiers, 12 dB apart) for the steps that clip at it. Every few seconds the sweep visits only those steps, at their
// gains; in the rows between they keep what it saw (dsp/src/sweep.rs puts the rows together).
// Pure, for tests: the worker does what `SweepGain` says.
import { LNA_STEPS } from "./hackrf.ts";
import { nearestStep } from "./spec.ts";

/** Rows come out on the scale of 52 dB (LNA 32 + VGA 20, the app's gain before this one), whatever gain they were
 *  received at, so the map and the detector's history stay put. */
export const REF_GAIN = 52;
/** HackRF's front-end amplifier, dB. */
export const AMP_DB = 11;

const START_GAIN = 52;
const START_GAIN_AMP = 44;
const MAX_GAIN = 72;
/** LNA goes no higher in the sweep: past it strong transmitters outside the filter, which the converter does not
 *  show as clipping, make false ones (README). HackRF One stops at 32, a step before its last, a Pro at 33, its last. */
const MAX_LNA = 33;
/** A step with more clipped samples than this is too loud (as RTL-SDR's). */
const CLIP = 0.002;
/** Noise RMS of quiet steps aimed at, int8 levels: at 1 the converter's rounding hides weak signals. */
const NOISE_RMS = 2.5;
const NOISE_LOW = 2;
/** Between the gains, dB: a step moved one down is neither likely to clip there too nor to sink under the rounding. */
const TIER_DB = 12;
/** A step well under clipping at its lower gain (RMS) is tried at the one above... */
const RAISE_BELOW_RMS = 8;
/** ...once it has not clipped there for this long (Wi-Fi comes and goes). */
const CLEAN_MS = 30_000;
/** Loud steps are visited this often: a visit costs some 50 ms for each gain. */
const VISIT_EVERY_MS = 2500;

type Loud = {
  /** Which of the lower gains it is taken at, from 1. */
  tier: number;
  /** When it last clipped at the gain above. */
  clippedAt: number;
  /** Received at its gain since it was last due. */
  fresh: boolean;
};

/** LNA (one of its `steps`) and VGA (2 dB steps) for a total gain: on HackRF One 52 is 32 + 20, 72 is 32 + 40. */
export function splitSweepGain(total: number, steps: readonly number[] = LNA_STEPS): { lna: number; vga: number } {
  const lna = nearestStep(steps.filter((db) => db <= MAX_LNA), total * 0.6);
  return { lna, vga: Math.max(0, Math.min(62, Math.floor((total - lna) / 2) * 2)) };
}

const even = (db: number) => Math.round(db / 2) * 2;

export class SweepGain {
  /** LNA + VGA of the usual gain, dB: what is aimed at, `gains` has what the steps make of it. */
  high: number;
  /** Loud steps (20 MHz, counted from the bottom of the range). */
  readonly loud = new Map<number, Loud>();
  /** Nonzero for the steps the sweep visits (known steady transmitters' bands may be left out of it). */
  readonly swept: Uint8Array;
  readonly steps: number;
  readonly amp: boolean;
  private readonly lna: readonly number[];
  private ceiling = MAX_GAIN;
  private visitedAt = -Infinity;

  /** `lna`: the steps of the radio's LNA, dB. */
  constructor(steps: number, amp: boolean, lna: readonly number[] = LNA_STEPS) {
    this.steps = steps;
    this.amp = amp;
    this.lna = lna;
    this.high = amp ? START_GAIN_AMP : START_GAIN;
    this.swept = new Uint8Array(steps).fill(1);
  }

  /** The sweep starts anew: what the loud steps gave last time is old. */
  restart() {
    for (const l of this.loud.values()) l.fresh = false;
  }

  private total(tier: number) {
    return Math.max(0, this.high - TIER_DB * tier);
  }

  /** LNA, VGA and amplifier for the usual gain (tier 0) or a lower one. */
  gains(tier: number) {
    return { ...splitSweepGain(this.total(tier), this.lna), amp: this.amp };
  }

  /** How far a gain is above the rows' scale, dB. */
  offsetDb(tier: number): number {
    const { lna, vga } = this.gains(tier);
    return lna + vga + (this.amp ? AMP_DB : 0) - REF_GAIN;
  }

  /** Which gain each step is taken at, for the assembler. */
  tiers(): Uint8Array {
    const t = new Uint8Array(this.steps);
    for (const [k, l] of this.loud) t[k] = l.tier;
    return t;
  }

  /** The steps the sweep visits at this lower gain, ascending. */
  stepsAt(tier: number): number[] {
    return [...this.loud].filter(([k, l]) => l.tier === tier && this.swept[k]).map(([k]) => k).sort((a, b) => a - b);
  }

  /** The gain to sweep at next: the first lower one with steps due, or the usual one. */
  due(): number {
    let tier = 0;
    for (const [k, l] of this.loud) if (!l.fresh && this.swept[k] && (!tier || l.tier < tier)) tier = l.tier;
    return tier;
  }

  /** A row at the usual gain is done; `levels`: RMS and clipped fraction of each step (NaN: not received). Returns
   *  the steps found loud just now (the row has them clipped) and whether the usual gain changed. */
  row(levels: Float32Array, now: number): { found: number[]; changed: boolean } {
    const found: number[] = [];
    const quiet: number[] = [];
    let seen = 0;
    let clipped = 0;
    for (let k = 0; k < this.steps; k++) {
      const rms = levels[2 * k];
      if (!(rms >= 0)) continue;
      seen++;
      const l = this.loud.get(k);
      if (levels[2 * k + 1] > CLIP) {
        clipped++;
        if (l?.tier === 1) l.clippedAt = now;
        else if (!l) {
          this.loud.set(k, { tier: 1, clippedAt: now, fresh: false });
          found.push(k);
        }
      } else if (!l) quiet.push(rms);
      else if (l.tier === 1 && now - l.clippedAt > CLEAN_MS) this.loud.delete(k);
    }
    // half the range too loud: the usual gain is too high, not the steps
    if (seen && clipped * 2 > seen && this.high > 0) {
      this.loud.clear();
      this.high = this.ceiling = Math.max(0, this.high - 8);
      return { found, changed: true };
    }

    quiet.sort((a, b) => a - b);
    const noise = quiet[Math.floor(quiet.length / 5)];
    if (noise < NOISE_LOW && this.high < this.ceiling) {
      const up = Math.max(2, Math.min(8, even(20 * Math.log10(NOISE_RMS / Math.max(noise, 0.2)))));
      this.high = Math.min(this.ceiling, this.high + up);
      this.restart(); // the lower gains go up with it
      return { found, changed: true };
    }
    if (now - this.visitedAt >= VISIT_EVERY_MS) {
      this.visitedAt = now;
      this.restart();
    }
    return { found, changed: false };
  }

  /** The sweep has been to the steps of a lower gain. */
  visited(tier: number, levels: Float32Array, now: number) {
    for (const [k, l] of this.loud) {
      if (l.tier !== tier) continue;
      const rms = levels[2 * k];
      l.fresh = true; // also one that did not come: it must not hold the sweep up
      if (levels[2 * k + 1] > CLIP && this.total(tier) > 0) {
        l.tier++;
        l.clippedAt = now;
        l.fresh = false;
      } else if (rms < RAISE_BELOW_RMS && tier > 1 && now - l.clippedAt > CLEAN_MS) {
        l.tier--;
        l.clippedAt = now;
        l.fresh = false;
      }
    }
  }
}
