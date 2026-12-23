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

/** The emitter category an aircraft announces, in words. */
const CATEGORY: Record<string, () => string> = {
  light: () => tr("light aircraft"),
  small: () => tr("small aircraft"),
  large: () => tr("large aircraft"),
  "high-vortex": () => tr("large aircraft, heavy wake"),
  heavy: () => tr("heavy aircraft"),
  "high-performance": () => tr("high-performance aircraft"),
  rotorcraft: () => tr("helicopter"),
  glider: () => tr("glider"),
  balloon: () => tr("balloon"),
  skydiver: () => tr("parachutist"),
  ultralight: () => tr("ultralight"),
  drone: () => tr("drone"),
  spacecraft: () => tr("spacecraft"),
  "emergency vehicle": () => tr("emergency vehicle"),
  "service vehicle": () => tr("service vehicle"),
  obstruction: () => tr("ground obstruction"),
};

export const aircraftCategory = (a: Aircraft): string | null => (a.category ? (CATEGORY[a.category]?.() ?? a.category) : null);

/** How tight the position is (NACp 1–11), as the radius it is good to, metres. */
const NACP_M: Record<number, number> = { 1: 18520, 2: 7408, 3: 3704, 4: 1852, 5: 926, 6: 556, 7: 185, 8: 93, 9: 30, 10: 10, 11: 3 };

/** The data-quality facts an aircraft gives about itself: how good its position is, and which ADS-B version it speaks. */
export function aircraftQuality(a: Aircraft): string[] {
  const facts: string[] = [];
  if (a.nav_accuracy != null && NACP_M[a.nav_accuracy] != null) facts.push(tr("position good to {m} m", { m: num(NACP_M[a.nav_accuracy], 0, true) }));
  if (a.adsb_version != null) facts.push(tr("ADS-B version {n}", { n: String(a.adsb_version) }));
  return facts;
}

/** The autopilot/FMS altitude the aircraft is set to, and its pressure setting, in words; null when it sends neither. */
export function selectedAltitude(a: Aircraft): string | null {
  if (a.selected_altitude_ft == null) return null;
  const qnh = a.qnh_hpa != null ? ` (${tr("QNH {q} hPa", { q: num(a.qnh_hpa, 0) })})` : "";
  return tr("set to {m} m", { m: num(a.selected_altitude_ft * 0.3048, 0, true) }) + qnh;
}

/** The aircraft heard shortly before the latest report. */
export function recent(h: AdsbHeard): SeenAircraft[] {
  return h.aircraft.filter((a) => (a.seen ?? h.at) >= h.at - RECENT_MS);
}
