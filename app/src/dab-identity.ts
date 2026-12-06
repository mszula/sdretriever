// A DAB ensemble's recognition over time: a FIC that named the ensemble is the transmitter's own word, and one later
// capture without a null symbol (the tuner overloaded, a weak moment, a fade) does not undo it.
import type { Classification, DabReport, Evidence } from "./radio/protocol.ts";

/** How long a FIC that named an ensemble outweighs captures that find no DAB there. */
export const DAB_KEEP_MS = 7 * 86_400_000;

/** What an earlier recognition left: its class and the DAB report it read (with when). */
type Earlier = { class: string; dab?: (DabReport & { at: number }) | null };

/** The classification to store instead of `c` when `c` only says "no DAB null symbol here" about an ensemble whose
 *  FIC came through within DAB_KEEP_MS: DAB again, with the evidence of that FIC. Null when `c` stands. */
export function keepNamedDab(old: Earlier | undefined, c: Classification, now: number): Classification | null {
  const dab = old?.dab;
  if (!dab || dab.fibs_ok === 0 || now - dab.at > DAB_KEEP_MS) return null;
  if (!c.evidence.some((e) => e.key === "dab_no_null")) return null;
  const evidence: Evidence[] = [
    ...c.evidence.filter((e) => !e.key.startsWith("dab_")),
    { key: "dab_frames", value: dab.frames, detail: Math.round(dab.null_db).toString() },
    { key: "dab_fibs", value: dab.fibs_ok, detail: dab.fibs.toString() },
  ];
  return { class: "dab", family: "broadcast", confidence: 0.99, evidence };
}
