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

const EMERGENCY: Record<NonNullable<Aircraft["emergency"]>, () => string> = {
  general: () => tr("emergency"),
  medical: () => tr("medical emergency"),
  fuel: () => tr("minimum fuel"),
  radio: () => tr("radio failure"),
  unlawful: () => tr("hijacking"),
  downed: () => tr("downed aircraft"),
};

/** The emergency an aircraft declares, or its code stands for. */
export const aircraftAlarm = (a: Aircraft): string | null => (a.emergency ? EMERGENCY[a.emergency]() : ((a.squawk && SPECIAL[a.squawk]?.()) ?? null)) || null;

/** Whether that is a call for help. Ambulance flights say "medical" on every flight. */
export const inEmergency = (a: Aircraft): boolean => (!!a.squawk && a.squawk in SPECIAL) || (!!a.emergency && a.emergency !== "medical");

/** How long an aircraft followed has to stay in an emergency: a pilot who dials a code passes through others. */
const LASTS_S = 10;

/** The aircraft in an emergency that lasts. `since`: when each began, in seconds of the session, kept between calls. */
export function lastingEmergencies(since: Map<string, number>, aircraft: Aircraft[]): Aircraft[] {
  return aircraft.filter((a) => {
    if (!inEmergency(a)) {
      since.delete(a.icao);
      return false;
    }
    if (!since.has(a.icao)) since.set(a.icao, a.last_s);
    return a.last_s - since.get(a.icao)! >= LASTS_S;
  });
}

/** All its speeds in knots: "450 kt GS", "280 kt IAS", "Mach 0.78". */
export function aircraftSpeeds(a: Aircraft): string[] {
  const kt = (v: number | null | undefined, kind: string) => v != null && `${num(v, 0, true)} kt ${kind}`.trim();
  return [
    kt(a.speed_kt, a.speed_kind),
    a.speed_kind !== "IAS" && kt(a.indicated_kt, "IAS"),
    a.speed_kind !== "TAS" && kt(a.true_kt, "TAS"),
    a.mach != null && `Mach ${num(a.mach, 2)}`,
  ].filter((v): v is string => !!v);
}

/** Where it points, which the wind sets apart from where it goes, what the autopilot is set to, and its bank. */
export function aircraftAttitude(a: Aircraft): string[] {
  return [
    a.heading_deg != null && tr("magnetic heading {deg}°", { deg: num(a.heading_deg) }),
    a.selected_heading_deg != null && tr("set to {deg}°", { deg: num(a.selected_heading_deg) }),
    a.roll_deg != null && Math.abs(a.roll_deg) >= 2 && tr("banked {deg}°", { deg: num(Math.abs(a.roll_deg)) }),
  ].filter((v): v is string => !!v);
}

/** The aircraft heard shortly before the latest report. */
export function recent(h: AdsbHeard): SeenAircraft[] {
  return h.aircraft.filter((a) => (a.seen ?? h.at) >= h.at - RECENT_MS);
}
