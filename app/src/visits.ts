// Listening sessions ("sesje" in the interface; `Visit` here, because a scan run is called a session all over the
// store). What is heard in one place belongs together: another city has other stations on the same frequencies, so
// each visit has signals, devices and stations of its own and recognition never carries a name over.
import type { AcarsHeard } from "./acars.ts";
import type { AeroHeard } from "./aero.ts";
import type { AirChannel } from "./airband.ts";
import type { AisHeard } from "./ais.ts";
import type { TvGuide } from "./epg.ts";
import type { HfdlHeard } from "./hfdl.ts";
import type { TimecodeHeard } from "./timecode.ts";
import type { NavtexMessage } from "./navtex.ts";
import type { SafetyMessage } from "./safetynet.ts";
import type { WeatherReport } from "./synop.ts";
import type { TeletypeText } from "./teletype.ts";
import type { HamStation } from "./hams.ts";
import type { SstvPicture } from "./sstv.ts";
import type { DscSaved } from "./dsc.ts";
import type { BeaconSaved } from "./sarsat.ts";
import type { TrailsHeard } from "./trails.ts";
import type { HydrogenSaved } from "./hydrogen.ts";
import type { GalileoSaved } from "./galileo.ts";
import { distanceM, type Position } from "./geo.ts";
import type { Looks } from "./hours.ts";
import { locale } from "./i18n.ts";

export type Visit = {
  /** When it began, ms since the epoch (bumped by one if taken). */
  id: number;
  /** The user's name for it. */
  name?: string;
  start: number;
  /** When something was last heard in it. */
  last: number;
  /** When the user last began it or came back to it by hand: their word goes before the guess below. */
  opened?: number;
  /** Heard in a recording opened in the app, not on the air: which one (recordingKey). */
  recording?: string;
  /** Where it began, when the location was known. */
  place?: Position;
  /** ACARS heard in it. */
  acars?: AcarsHeard;
  /** Aircraft over oceans and their ground stations heard in it (HFDL). */
  hfdl?: HfdlHeard;
  /** The same by satellite (Inmarsat Aero). */
  aero?: AeroHeard;
  /** The time signals heard in it. */
  timecode?: TimecodeHeard[];
  /** What coast stations broadcast to ships (NAVTEX), the latest first. */
  navtex?: NavtexMessage[];
  /** What satellites broadcast to ships (SafetyNET), the latest first. */
  safetynet?: SafetyMessage[];
  /** Radioteletype and Morse read while it was listened to, the latest first. */
  teletype?: TeletypeText[];
  /** Weather reports of stations and ships that were in it, the latest of each. */
  weather?: WeatherReport[];
  /** Radio amateurs heard in FT8, FT4, JS8 and WSPR, the latest first. */
  hams?: HamStation[];
  /** Pictures sent as sound (SSTV), the latest first. */
  sstv?: SstvPicture[];
  /** Ships and coast stations calling each other (DSC), from the monitor, the latest first. */
  dsc?: DscSaved[];
  /** Distress beacons on 406 MHz, the latest first. */
  sarsat?: BeaconSaved[];
  /** Meteors counted in it. */
  trails?: TrailsHeard;
  /** Profiles of the hydrogen line, the latest first. */
  hydrogen?: HydrogenSaved[];
  /** Checks of Galileo's signatures, the latest first. */
  galileo?: GalileoSaved[];
  /** Ships heard in it (AIS). */
  ais?: AisHeard;
  /** Channels of the airband somebody spoke on, by frequency. */
  air?: AirChannel[];
  /** What its television channels show in the coming days. */
  guide?: TvGuide;
  /** How many times the sweep looked at the band, hour by hour (Emitter.hours: how many of them heard a signal). */
  looks?: Looks[];
};

/** Without a location, silence this long means another visit. */
export const VISIT_GAP_MS = 6 * 3_600_000;
/** As far as this from where a visit began is still the same place. */
export const SAME_PLACE_M = 5_000;

const near = (a: Position, b: Position) => distanceM(a, b) <= SAME_PLACE_M + a.accuracy + b.accuracy;

/** What tells one recording from another: opened again, it goes back to its visit. */
export const recordingKey = (r: { name: string; samples: { size: number } }): string => `${r.name}|${r.samples.size}`;

/** The latest of the visits where the app listened to the air. */
export const latestOnAir = (visits: Visit[]): Visit | null => visits.reduce<Visit | null>((a, v) => (v.recording !== undefined || (a && a.last >= v.last) ? a : v), null);

/** The visit new results from the air belong to; null: none of these, begin another. `blank`: nothing was heard in the
 *  current one yet, so it gives way to a known place and serves as the new one otherwise. */
export function visitFor(visits: Visit[], current: Visit | null, here: Position | null, now: number, blank = false): Visit | null {
  if (current) {
    if (current.opened !== undefined && now - current.opened < VISIT_GAP_MS) return current;
    const recent = now - current.last < VISIT_GAP_MS;
    if (!blank && (here && current.place ? near(here, current.place) : recent)) return current;
  }
  // back somewhere known, however long ago
  const known = visits
    .filter((v) => here && v.place && v.recording === undefined && near(here, v.place) && !(blank && v === current))
    .sort((a, b) => b.last - a.last);
  return known[0] ?? (blank ? current : null);
}

/** The user's name, or when it was: "9 Dec, 22:42–23:10", with the year when it is not this one. */
export function visitName(v: Visit, now = Date.now()): string {
  if (v.name) return v.name;
  const year = new Date(now).getFullYear();
  const old = new Date(v.start).getFullYear() !== year || new Date(v.last).getFullYear() !== year;
  const f = new Intl.DateTimeFormat(locale(), {
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
    ...(old ? { year: "numeric" } : {}),
  });
  return f.formatRange(v.start, Math.max(v.start, v.last));
}
