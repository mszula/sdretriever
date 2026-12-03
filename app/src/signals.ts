// Current detections from all radios, joined with the band plan and the inventory.
import { CATEGORIES, bandAt, type Band } from "./bands.ts";
import type { Emitter } from "./inventory.ts";
import type { DetectedSignal, RadioKind } from "./radio/protocol.ts";
import { store, type RadioState } from "./store.ts";

export type Entry = {
  key: string;
  radio: RadioKind;
  s: DetectedSignal;
  band: Band;
  color: string;
  emitter?: Emitter;
  /** Not in the inventory before this scan session. */
  isNew: boolean;
};

export type Selection = { radio: RadioKind; freq: number } | null;

export function currentEntries(radios: Record<RadioKind, RadioState>, sessionStart: number): Entry[] {
  const out: Entry[] = [];
  for (const r of Object.values(radios)) {
    for (const s of r.signals) {
      const band = bandAt(s.freq);
      const emitter = store.inventory.match(s);
      out.push({
        key: `${r.kind}:${Math.round(s.freq / 1e3)}`,
        radio: r.kind,
        s,
        band,
        color: CATEGORIES[band.category].color,
        emitter,
        isNew: !emitter || emitter.firstSeen >= sessionStart,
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
