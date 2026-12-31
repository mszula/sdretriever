// Hydrogen of the Milky Way, as the noise of the sky shows it (dsp/src/hydrogen.rs).
import type { HydrogenProfile } from "./radio/protocol.ts";

/** Its line at rest. */
export const HYDROGEN_HZ = 1_420_405_752;

/** One session: `at` when it began, ms since the epoch. */
export type HydrogenSaved = { at: number; profile: HydrogenProfile };

/** An antenna turned elsewhere is another session, so a visit has several. */
const KEEP = 20;
/** Less listening than this shows nothing, and is kept only if it did. */
const ENOUGH_S = 60;

/** A session's profile as it stands now, among those of the visit, the latest first. */
export function addHydrogen(old: HydrogenSaved[] | undefined, now: HydrogenSaved): HydrogenSaved[] {
  const others = (old ?? []).filter((s) => s.at !== now.at);
  if (now.profile.seconds < ENOUGH_S && !now.profile.peak) return others;
  const share = now.profile.share.map((v) => Math.round(v * 1e5) / 1e5);
  return [{ at: now.at, profile: { ...now.profile, share } }, ...others].sort((a, b) => b.at - a.at).slice(0, KEEP);
}

/** The same visit in two places: of a session, whichever has more of it. */
export function joinHydrogen(a: HydrogenSaved[], b: HydrogenSaved[]): HydrogenSaved[] {
  const all = new Map(a.map((s) => [s.at, s]));
  for (const s of b) if ((all.get(s.at)?.profile.seconds ?? -1) < s.profile.seconds) all.set(s.at, s);
  return [...all.values()].sort((x, y) => y.at - x.at).slice(0, KEEP);
}
