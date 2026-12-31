// The beacons that aircraft navigate by: what to call them, and which glide path belongs to which ILS.
import { tr } from "./i18n.ts";
import type { VorReport } from "./radio/protocol.ts";

/** The glide path of a localizer (ICAO Annex 10, volume I, 3.1.6), MHz: a pilot tunes one frequency and gets both. The
 *  channels in between, 50 kHz up, have theirs 150 kHz down. */
const GLIDE_PATHS: Record<string, number> = {
  108.1: 334.7, 108.3: 334.1, 108.5: 329.9, 108.7: 330.5, 108.9: 329.3, 109.1: 331.4, 109.3: 332.0, 109.5: 332.6, 109.7: 333.2,
  109.9: 333.8, 110.1: 334.4, 110.3: 335.0, 110.5: 329.6, 110.7: 330.2, 110.9: 330.8, 111.1: 331.7, 111.3: 332.3, 111.5: 332.9,
  111.7: 333.5, 111.9: 331.1,
};

/** The localizer that a glide path on `hz` goes with, Hz. */
export function localizerOf(hz: number): number | null {
  const khz = Math.round(hz / 50e3) * 50;
  for (const [mhz, path] of Object.entries(GLIDE_PATHS)) {
    if (khz === Math.round(path * 1e3)) return Number(mhz) * 1e6;
    if (khz === Math.round(path * 1e3) - 150) return Math.round(Number(mhz) * 1e3 + 50) * 1e3;
  }
  return null;
}

/** Where the beacons are: VOR and localizers, glide paths, markers, NDBs. */
const BANDS: [number, number][] = [[107.95e6, 118e6], [328.9e6, 335.3e6], [74.9e6, 75.1e6], [190e3, 535e3]];
export const inNavaidBand = (hz: number): boolean => BANDS.some(([lo, hi]) => hz >= lo && hz <= hi);

export function navaidName(v: VorReport): string {
  switch (v.kind) {
    case "gs": return tr("ILS glide path");
    case "outer": return tr("Outer marker");
    case "middle": return tr("Middle marker");
    case "inner": return tr("Inner marker");
    default: return `${v.kind === "ils" ? "ILS" : v.kind === "ndb" ? "NDB" : "VOR"} ${v.ident ?? ""}`.trim();
  }
}
