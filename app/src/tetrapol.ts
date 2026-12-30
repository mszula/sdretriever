// A TETRAPOL channel (dsp/src/tetrapol.rs): which network and cell it belongs to, kept over captures. A cell says it once
// in two seconds, which a capture may miss. Calls and the radios' numbers never leave the decoder.
import { tr } from "./i18n.ts";
import type { TetrapolReport, TetrapolSystem } from "./radio/protocol.ts";

export type TetrapolHeard = {
  /** Null until the cell has introduced itself. */
  system: TetrapolSystem | null;
  /** A channel with a call on it rather than a control channel. */
  speech: boolean;
  at: number;
};

const sameCell = (a: TetrapolSystem, b: TetrapolSystem) => a.base_network === b.base_network && a.switch === b.switch && a.station === b.station;

export function mergeTetrapol(old: TetrapolHeard | undefined, r: TetrapolReport, now: number): TetrapolHeard {
  const before = old?.system ?? null;
  // a cell that lost its network no longer says which one that is
  const system = r.system?.cut_off && before && sameCell(before, r.system) ? { ...before, cut_off: true } : (r.system ?? before);
  return { system, speech: r.speech > r.data, at: now };
}

/** The cell's number: its part of the network, the switch there and the base station. */
export const tetrapolCell = (s: TetrapolSystem): string => `${s.base_network}-${s.switch}-${s.station}`;

/** "network 9, area 21, cell 200-13-42", or what there is instead. */
export function tetrapolFacts(t: TetrapolHeard): string {
  const s = t.system;
  if (!s) return t.speech ? tr("a call") : "";
  return [s.network !== null && tr("network {n}", { n: s.network }), s.area !== null && tr("area {n}", { n: s.area }), tr("cell {n}", { n: tetrapolCell(s) })].filter(Boolean).join(", ");
}
