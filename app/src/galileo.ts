// Whether the navigation satellites are the real ones, which Galileo's signatures tell (dsp/src/galileo.rs, osnma.rs).
import { locale } from "./i18n.ts";
import type { GalileoReport, GalileoSatellite } from "./radio/protocol.ts";

/** E1, the same place as GPS's L1. */
export const GALILEO_HZ = 1_575_420_000;

/** One check: `at` when it began, ms since the epoch. */
export type GalileoSaved = { at: number } & Pick<GalileoReport, "verdict" | "reception" | "seconds" | "ahead_s"> & { satellites: Omit<GalileoSatellite, "pages">[] };

const KEEP = 20;
/** A shorter check that came to nothing says nothing, not even that no satellite is heard. */
const ENOUGH_S = 60;

/** A check as it stands now, among those of the visit, the latest first. */
export function addGalileo(old: GalileoSaved[] | undefined, at: number, { verdict, reception, seconds, ahead_s, satellites }: GalileoReport): GalileoSaved[] {
  const others = (old ?? []).filter((s) => s.at !== at);
  if (verdict === "unknown" && seconds < ENOUGH_S) return others;
  const heard = satellites.map(({ prn, cn0_db, confirmed, refuted }) => ({ prn, cn0_db: Math.round(cn0_db * 10) / 10, confirmed, refuted }));
  return [{ at, verdict, reception, seconds: Math.round(seconds), ahead_s, satellites: heard }, ...others].sort((a, b) => b.at - a.at).slice(0, KEEP);
}

/** The same visit in two places: of a check, whichever has more of it. */
export function joinGalileo(a: GalileoSaved[], b: GalileoSaved[]): GalileoSaved[] {
  const all = new Map(a.map((s) => [s.at, s]));
  for (const s of b) if ((all.get(s.at)?.seconds ?? -1) < s.seconds) all.set(s.at, s);
  return [...all.values()].sort((x, y) => y.at - x.at).slice(0, KEEP);
}

const UNITS = [["day", 86_400], ["hour", 3600], ["minute", 60], ["second", 1]] as const;

/** "40 seconds", "3 hours": in the largest unit there are two of. */
export function howLong(seconds: number): string {
  const s = Math.abs(seconds);
  const [unit, long] = UNITS.find(([, long]) => s >= 2 * long) ?? UNITS[3];
  return new Intl.NumberFormat(locale(), { style: "unit", unit, unitDisplay: "long", maximumFractionDigits: 0 }).format(s / long);
}
