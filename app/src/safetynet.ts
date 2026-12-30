// SafetyNET heard in a visit: what satellites broadcast to ships on the open sea as text (dsp/src/inmarsat.rs). Only from
// the monitor: a message takes frames of 8.6 s, far longer than the captures of recognition.
import { msg, num, tr } from "./i18n.ts";
import { subjectOf } from "./navtex.ts";
import type { SafetyArea, SafetynetSummary } from "./radio/protocol.ts";
import { nearest, reaches, type Range } from "./radio/spec.ts";

/** The channels (NCS_HZ in inmarsat.rs), and where one stream takes them in, off them for the radio's DC spike: the
 *  Atlantic's east and the Pacific, then the Indian Ocean and the Atlantic's west. */
const STOPS = [
  { channels: [1541.45e6], tuneHz: 1541.15e6 },
  { channels: [1537.1e6, 1537.7e6], tuneHz: 1537.4e6 },
];
/** The frequencies to ask a radio about. */
export const SAFETYNET_HZ = STOPS.flatMap((s) => s.channels);

/** A monitor goes on to the next stop after this long without a satellite: a frame may take 20 s to come. */
export const SAFETYNET_QUIET_S = 45;

/** Where a monitor tunes in turn. */
export const safetynetStops = (r: Range): number[] => STOPS.filter((s) => s.channels.some((hz) => reaches(r, hz))).map((s) => nearest(r, s.tuneHz));

/** Times in ms since the epoch. */
export type SafetyMessage = {
  hz: number;
  /** The ocean region of the satellite (REGIONS); null before it said so. */
  region: number | null;
  id: number;
  kind: "warning" | "distress" | "rescue" | "general";
  /** 0 routine, 1 safety, 2 urgency, 3 distress. */
  priority: number;
  area: SafetyArea | null;
  text: string;
  at: number;
  last: number;
  whole: boolean;
};

const KEEP = 200;
/** A number stands for the same message this long: it comes again after six minutes, and at hours of its own until it is
 *  called off. */
const SAME_MS = 72 * 3_600_000;

const same = (a: SafetyMessage, b: SafetyMessage) => a.id === b.id && a.region === b.region && a.kind === b.kind && Math.abs(a.last - b.last) < SAME_MS;
const better = (old: SafetyMessage, now: SafetyMessage) => (old.whole !== now.whole ? old.whole : old.text.length > now.text.length);

/** Two lists as one, the latest first. */
export function joinSafetynet(old: SafetyMessage[], now: SafetyMessage[]): SafetyMessage[] {
  const out = [...old];
  for (const m of now) {
    const i = out.findIndex((x) => same(x, m));
    if (i < 0) out.push(m);
    else out[i] = { ...(better(out[i], m) ? out[i] : m), at: Math.min(out[i].at, m.at), last: Math.max(out[i].last, m.last) };
  }
  return out.sort((a, b) => b.last - a.last || a.id - b.id).slice(0, KEEP);
}

/** Adds what a stream that began at `startedAt` gave so far; the rest may be there already. */
export function addSafetynet(old: SafetyMessage[] | undefined, now: SafetynetSummary, startedAt: number): SafetyMessage[] {
  const ms = (t: number) => Math.round(startedAt + t * 1000);
  return joinSafetynet(old ?? [], now.messages.map(({ at_s, last_s, ...m }) => ({ ...m, at: ms(at_s), last: ms(last_s) })));
}

const REGIONS = [msg("western Atlantic"), msg("eastern Atlantic"), msg("Pacific"), msg("Indian Ocean")];

/** Which part of the oceans a satellite is for. */
export const oceanOf = (region: number | null): string | null => (region !== null && REGIONS[region] ? tr(REGIONS[region]) : null);

const ROMAN = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII", "XIII", "XIV", "XV", "XVI", "XVII", "XVIII", "XIX", "XX", "XXI"];

const degrees = (deg: number, plus: string, minus: string) => `${Math.abs(deg)}°${deg < 0 ? minus : plus}`;
const place = (lat: number, lon: number) => `${degrees(lat, "N", "S")} ${degrees(lon > 180 ? lon - 360 : lon, "E", "W")}`;

/** Which ships a message is for. */
export function areaName({ kind, area }: Pick<SafetyMessage, "kind" | "area">): string {
  switch (area?.shape) {
    case "navarea":
      return tr("Sea area {n}", { n: ROMAN[area.number] ?? String(area.number) });
    case "coast":
      return tr("Sea area {n}, coast {letter}", { n: ROMAN[area.number] ?? String(area.number), letter: area.coast });
    case "circle":
      return tr("Within {n} nautical miles of {place}", { n: num(area.nm), place: place(area.lat, area.lon) });
    case "rectangle":
      return tr("From {from} to {to}", { from: place(area.lat, area.lon), to: place(Math.min(90, area.lat + area.north), area.lon + area.east) });
    default:
      return kind === "general" ? tr("All ships") : tr("Ships in an area");
  }
}

/** What a message is, where its kind says so. */
export function safetyKind({ kind, area }: Pick<SafetyMessage, "kind" | "area">): string | null {
  if (kind === "distress") return tr("distress alert");
  if (kind === "rescue") return tr("search and rescue");
  return area?.shape === "coast" ? subjectOf(area.subject) : null;
}

/** About lives. */
export const isUrgent = (m: Pick<SafetyMessage, "kind" | "priority">): boolean => m.kind === "distress" || m.kind === "rescue" || m.priority === 3;
