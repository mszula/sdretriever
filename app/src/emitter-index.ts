// Finds the known emitter a detection belongs to. The inventory of a busy place grows to thousands of emitters, and
// every analysis asks for hundreds of detections (as does every redraw of the list): going through all of them each
// time froze the page, so they are filed by megahertz.
import type { Emitter } from "./inventory.ts";
import type { DetectedSignal } from "./radio/protocol.ts";

const TOLERANCE_HZ = 100e3;
const BUCKET_HZ = 1e6;

type Range = Pick<DetectedSignal, "freq" | "freq_lo" | "freq_hi">;

/** The emitter that a detection's peak falls inside the band of (± 100 kHz), or the other way round. */
export function hits(s: Range, e: Emitter): boolean {
  return (
    (s.freq >= e.freqLo - TOLERANCE_HZ && s.freq <= e.freqHi + TOLERANCE_HZ) ||
    (e.freq >= s.freq_lo - TOLERANCE_HZ && e.freq <= s.freq_hi + TOLERANCE_HZ)
  );
}

/** Of the emitters that hit, the one nearest in frequency. */
export function nearest(s: Range, emitters: Iterable<Emitter | undefined>): Emitter | undefined {
  let best: Emitter | undefined;
  for (const e of emitters) if (e && hits(s, e) && (!best || Math.abs(e.freq - s.freq) < Math.abs(best.freq - s.freq))) best = e;
  return best;
}

export class EmitterIndex {
  private emitters: ReadonlyMap<number, Emitter>;
  private buckets = new Map<number, Set<number>>();

  constructor(emitters: ReadonlyMap<number, Emitter>) {
    this.emitters = emitters;
    for (const e of emitters.values()) this.add(e);
  }

  /** Files an emitter, new or moved. It stays where it was filed before too, which is harmless: a match is checked
   *  against where the emitter is now. */
  add(e: Emitter) {
    if (e.id === undefined) return;
    for (const k of keys(Math.min(e.freq, e.freqLo), Math.max(e.freq, e.freqHi))) {
      const b = this.buckets.get(k);
      if (b) b.add(e.id);
      else this.buckets.set(k, new Set([e.id]));
    }
  }

  match(s: Range): Emitter | undefined {
    return nearest(s, this.near(s));
  }

  private *near(s: Range): Generator<Emitter | undefined> {
    for (const k of keys(Math.min(s.freq, s.freq_lo), Math.max(s.freq, s.freq_hi))) {
      for (const id of this.buckets.get(k) ?? []) yield this.emitters.get(id);
    }
  }
}

function* keys(loHz: number, hiHz: number): Generator<number> {
  const last = Math.floor((hiHz + TOLERANCE_HZ) / BUCKET_HZ);
  for (let k = Math.floor((loHz - TOLERANCE_HZ) / BUCKET_HZ); k <= last; k++) yield k;
}
