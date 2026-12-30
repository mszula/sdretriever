// Satellites (dsp/src/meteor.rs, orbcomm.rs, iridium.rs, gnss.rs): a pass lasts a few minutes, and what each capture
// read adds to what earlier ones did.
import type { GnssSatellite, GnssSky, GnssSystem, IridiumReport, IridiumSatellite, MeteorReport, OrbcommReport } from "./radio/protocol.ts";

export type MeteorHeard = MeteorReport & { at: number };
/** Where the weather satellites send their pictures, the world over. */
export const lrptRange = (hz: number) => hz >= 137e6 && hz <= 138e6;
/** The picture of the latest Meteor pass followed here, as a JPEG data URL (so that an exported inventory keeps it):
 *  `drawn`, the scanner's channels it shows as red, green and blue; `startedAt`, when the pass's session began. */
export type LrptHeard = { image: string; width: number; height: number; lines: number; drawn: number[]; spacecraft: number | null; frames: number; startedAt: number; at: number };
export type OrbcommHeard = OrbcommReport & { at: number };
/** Every Iridium satellite heard here, with when it was last; the counts are the latest capture's. */
export type IridiumHeard = Omit<IridiumReport, "satellites"> & { satellites: (IridiumSatellite & { at: number })[]; at: number };

/** Navigation satellites: those of the latest look, strongest first, and every one found here ("G12"; a number alone, from
 *  before the other systems, is GPS's). */
export type GnssHeard = { satellites: GnssSatellite[]; seen: (string | number)[]; at: number };

const GNSS_SYSTEMS: [GnssSystem, name: string, letter: string][] = [["gps", "GPS", "G"], ["galileo", "Galileo", "E"], ["beidou", "BeiDou", "C"]];
const systemOf = (s: GnssSatellite) => GNSS_SYSTEMS.find(([id]) => id === (s.system ?? "gps"))!;

/** "GPS 12", "Galileo 5". */
export const gnssName = (s: GnssSatellite) => `${systemOf(s)[1]} ${s.prn}`;

/** "GPS, Galileo": the systems of these satellites. */
export const gnssSystems = (satellites: GnssSatellite[]) =>
  GNSS_SYSTEMS.filter(([id]) => satellites.some((s) => systemOf(s)[0] === id)).map(([, name]) => name).join(", ") || "GPS";

const union = <T extends number>(a: T[] = [], b: T[]) => [...new Set([...a, ...b])].sort((x, y) => x - y);

export function mergeMeteor(old: MeteorHeard | undefined, r: MeteorReport, now: number): MeteorHeard {
  return { ...r, spacecraft: r.spacecraft ?? old?.spacecraft ?? null, channels: union(old?.channels, r.channels), apids: union(old?.apids, r.apids), at: now };
}

export function mergeOrbcomm(old: OrbcommHeard | undefined, r: OrbcommReport, now: number): OrbcommHeard {
  return { ...r, satellites: union(old?.satellites, r.satellites), at: now };
}

/** Iridium's satellites over all captures: the beams each was heard in, its latest altitude. */
export function mergeIridium(old: IridiumHeard | undefined, r: IridiumReport, now: number): IridiumHeard {
  const byId = new Map((old?.satellites ?? []).map((s) => [s.id, s]));
  for (const s of r.satellites) {
    const o = byId.get(s.id);
    byId.set(s.id, { ...s, beams: union(o?.beams, s.beams), altitude_km: s.altitude_km ?? o?.altitude_km ?? null, frames: (o?.frames ?? 0) + s.frames, at: now });
  }
  return { ...r, satellites: [...byId.values()].sort((a, b) => a.id - b.id), at: now };
}

/** The sky changes over minutes: the latest look's satellites replace the ones before, and join those found here. */
export function mergeGnss(old: GnssHeard | undefined, r: GnssSky, now: number): GnssHeard {
  const seen = [...(old?.seen ?? []).map((s) => (typeof s === "number" ? `G${s}` : s)), ...r.satellites.map((s) => systemOf(s)[2] + s.prn)];
  return { satellites: r.satellites, seen: [...new Set(seen)].sort((a, b) => a.localeCompare(b, "en", { numeric: true })), at: now };
}
