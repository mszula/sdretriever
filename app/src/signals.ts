// Current detections from all radios, joined with the inventory (what they turned out to be) and, as a hint only,
// with the band plan of the chosen region.
import { bandAt, type Band } from "./bands.ts";
import { FAMILIES, type Family } from "./classes.ts";
import type { Emitter, Identity } from "./inventory.ts";
import type { DetectedSignal, RadioKind, RdsStation } from "./radio/protocol.ts";
import { store, type BandPlan, type RadioState } from "./store.ts";

export type Entry = {
  key: string;
  radio: RadioKind;
  s: DetectedSignal;
  /** What the band plan of the chosen region says lives there; null when hints are off or nothing matches. */
  hint: Band | null;
  family: Family;
  color: string;
  emitter?: Emitter;
  identity?: Identity;
  rds?: RdsStation;
  /** Not in the inventory before this scan session. */
  isNew: boolean;
  /** Looks like a HackRF clock line and nothing recognised it as a transmitter: hidden by default. */
  spur: boolean;
};

export type Selection = { radio: RadioKind; freq: number } | null;

/** Where a signal is: the frequency measured in its recognition capture (on the channel raster when the service
 *  has one) or, before that, the peak bin of the sweep. */
export function shownFreq(e: Entry): number {
  return e.identity?.channelHz ?? e.identity?.freqHz ?? e.s.freq;
}

export function currentEntries(radios: Record<RadioKind, RadioState>, sessionStart: number, plan: BandPlan): Entry[] {
  const out: Entry[] = [];
  for (const r of Object.values(radios)) {
    // a wide station split by the detector into a few pieces is still one transmitter: one row for it
    const byEmitter = new Map<number, DetectedSignal>();
    const lone: DetectedSignal[] = [];
    for (const s of r.signals) {
      const id = store.inventory.match(s)?.id;
      if (id === undefined) {
        lone.push(s);
        continue;
      }
      const prev = byEmitter.get(id);
      byEmitter.set(id, prev ? joined(prev, s) : s);
    }
    for (const s of [...byEmitter.values(), ...lone]) {
      const emitter = store.inventory.match(s);
      const identity = emitter?.identity;
      const family: Family = identity ? (identity.family as Family) in FAMILIES ? (identity.family as Family) : "unknown" : "pending";
      const band = plan === "pl" ? bandAt(s.freq) : null;
      out.push({
        key: `${r.kind}:${Math.round(s.freq / 1e3)}`,
        radio: r.kind,
        s,
        hint: band && band.category !== "other" ? band : null,
        family,
        color: FAMILIES[family].color,
        emitter,
        identity,
        rds: emitter?.rds,
        isNew: !emitter || emitter.firstSeen >= sessionStart,
        spur: s.clock_spur && !(identity && identity.family !== "unknown" && identity.family !== "carrier"),
      });
    }
  }
  // two inventory entries for one station (pieces recorded before it was recognised) land on the same channel:
  // keep the stronger
  const byChannel = new Map<string, Entry>();
  const rest: Entry[] = [];
  for (const e of out) {
    const ch = e.identity?.channelHz;
    if (ch === undefined) {
      rest.push(e);
      continue;
    }
    const k = `${e.radio}|${ch}`;
    const prev = byChannel.get(k);
    if (!prev || e.s.peak_db > prev.s.peak_db) byChannel.set(k, prev ? { ...e, s: joined(prev.s, e.s) } : e);
    else byChannel.set(k, { ...prev, s: joined(prev.s, e.s) });
  }
  return [...byChannel.values(), ...rest];
}

/** Two detections of one transmitter as one: the stronger one's peak over both ranges. */
function joined(a: DetectedSignal, b: DetectedSignal): DetectedSignal {
  const [top, other] = a.peak_db >= b.peak_db ? [a, b] : [b, a];
  return {
    ...top,
    freq_lo: Math.min(a.freq_lo, b.freq_lo),
    freq_hi: Math.max(a.freq_hi, b.freq_hi),
    activity: Math.max(top.activity, other.activity),
    clock_spur: top.clock_spur && other.clock_spur,
  };
}

/** The detection a selection points at: same radio, frequency inside its range (± 50 kHz), nearest peak. */
export function findEntry(entries: Entry[], sel: Selection): Entry | undefined {
  if (!sel) return undefined;
  let best: Entry | undefined;
  for (const e of entries) {
    if (e.radio !== sel.radio) continue;
    if (sel.freq < e.s.freq_lo - 50e3 || sel.freq > e.s.freq_hi + 50e3) continue;
    if (!best || Math.abs(e.s.freq - sel.freq) < Math.abs(best.s.freq - sel.freq)) best = e;
  }
  return best;
}

export function kindText(s: DetectedSignal): string {
  const pct = Math.round(s.activity * 100);
  if (s.kind === "continuous") return `nadaje cały czas (${pct}% przebiegów)`;
  if (s.kind === "intermittent") return `pojawia się i znika (${pct}% przebiegów)`;
  return `krótkie paczki: ${s.bursts} z ${s.sweeps} przebiegów`;
}

export function kindShort(s: DetectedSignal): string {
  if (s.kind === "continuous") return "ciągły";
  if (s.kind === "intermittent") return "przerywany";
  return `paczki ${s.bursts}/${s.sweeps}`;
}

const rtf = new Intl.RelativeTimeFormat("pl", { numeric: "auto" });

export function ago(t: number): string {
  const s = (t - Date.now()) / 1000;
  if (s > -60) return "przed chwilą";
  if (s > -3600) return rtf.format(Math.round(s / 60), "minute");
  if (s > -86400) return rtf.format(Math.round(s / 3600), "hour");
  return rtf.format(Math.round(s / 86400), "day");
}

export { plural } from "./words.ts";
