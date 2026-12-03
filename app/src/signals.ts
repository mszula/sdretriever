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

export function currentEntries(radios: Record<RadioKind, RadioState>, sessionStart: number, plan: BandPlan): Entry[] {
  const out: Entry[] = [];
  for (const r of Object.values(radios)) {
    for (const s of r.signals) {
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
  return out;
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

/** Polish plural: 1 sygnał, 2 sygnały, 5 sygnałów. */
export function plural(n: number, one: string, few: string, many: string): string {
  if (n === 1) return one;
  const d = n % 10;
  const t = n % 100;
  return d >= 2 && d <= 4 && (t < 12 || t > 14) ? few : many;
}
