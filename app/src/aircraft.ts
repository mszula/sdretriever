// Aircraft heard on a card over all its captures and tracking sessions, not only the latest one.
import { num, tr, trn } from "./i18n.ts";
import type { AdsbReport, Aircraft, ModeAc } from "./radio/protocol.ts";

/** An aircraft with when it was last heard (ms); what was saved before it had none. */
export type SeenAircraft = Aircraft & { seen?: number };

/** A code heard in replies to modes A and C, with when it was last heard (ms). */
export type SeenCode = ModeAc & { seen: number };

/** `frames` and `seconds` are the latest report's, `at` its time. */
export type AdsbHeard = Omit<AdsbReport, "aircraft" | "mode_ac"> & { aircraft: SeenAircraft[]; mode_ac?: SeenCode[]; at: number };

const KEEP = 300;

/** How far back the map goes from the latest report: places from an earlier day do not pass for now. */
const RECENT_MS = 10 * 60_000;

/** Adds what a capture or a tracking session heard, at `now`, to what was heard here before. An aircraft heard again
 *  takes its newer state and the others stay, so saving a session again as it goes on adds nothing twice. */
export function mergeAircraft(old: AdsbHeard | undefined, r: AdsbReport, now: number): AdsbHeard {
  const by = new Map((old?.aircraft ?? []).map((a) => [a.icao, a.seen === undefined ? { ...a, seen: old!.at } : a]));
  // `last_s` counts from the start of the report, which lasted `seconds`
  for (const a of r.aircraft) by.set(a.icao, { ...a, seen: Math.round(now - Math.max(0, r.seconds - a.last_s) * 1000) });
  const aircraft = [...by.values()].sort((a, b) => (b.seen ?? 0) - (a.seen ?? 0)).slice(0, KEEP);
  // tracking hears no replies to modes A and C: what a capture heard stays
  const codes = new Map((old?.mode_ac ?? []).map((m) => [m.code, m]));
  for (const m of r.mode_ac ?? []) codes.set(m.code, { ...m, seen: now });
  const mode_ac = [...codes.values()].sort((a, b) => b.seen - a.seen).slice(0, 20);
  return { frames: r.frames, seconds: r.seconds, aircraft, ...(mode_ac.length ? { mode_ac } : {}), at: now };
}

const SPECIAL: Record<string, () => string> = { "7500": () => tr("hijacking"), "7600": () => tr("radio failure"), "7700": () => tr("emergency") };

/** What a code may mean: the emergencies, or the altitude its bits say if it answered mode C. */
export function codeFacts(m: ModeAc): string[] {
  const special = SPECIAL[m.code]?.();
  return [special ?? (m.altitude_ft !== null && tr("or {m} m", { m: num(m.altitude_ft * 0.3048, 0, true) })), trn(m.replies, "{n} reply", "{n} replies")].filter(
    (v): v is string => !!v,
  );
}

/** The aircraft heard shortly before the latest report. */
export function recent(h: AdsbHeard): SeenAircraft[] {
  return h.aircraft.filter((a) => (a.seen ?? h.at) >= h.at - RECENT_MS);
}
