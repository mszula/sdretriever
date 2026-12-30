// Satellites (dsp/src/meteor.rs, orbcomm.rs, iridium.rs, gnss.rs): a pass lasts a few minutes, and what each capture
// read adds to what earlier ones did.
import { tr } from "./i18n.ts";
import type { GnssSatellite, GnssSky, GnssSystem, IridiumReport, IridiumSatellite, MeteorReport, OrbcommReport } from "./radio/protocol.ts";

export type MeteorHeard = MeteorReport & { at: number };
/** Where the weather satellites send their pictures, the world over. */
export const lrptRange = (hz: number) => hz >= 137e6 && hz <= 138e6;
export const LRPT_WIDTH_HZ = 120e3;
/** The picture of the latest Meteor pass followed here, as a JPEG data URL (so that an exported inventory keeps it):
 *  `drawn`, the scanner's channels it shows as red, green and blue; `startedAt`, when the pass's session began. */
export type LrptHeard = { image: string; width: number; height: number; lines: number; drawn: number[]; spacecraft: number | null; frames: number; startedAt: number; at: number };
export type OrbcommHeard = OrbcommReport & { at: number };
/** Every Iridium satellite heard here, with when it was last; the counts are the latest capture's. */
export type IridiumHeard = Omit<IridiumReport, "satellites"> & { satellites: (IridiumSatellite & { at: number })[]; at: number };

/** Where navigation satellites send (dsp/src/gnss.rs `Band`), all of them under the noise: `hz` and `widthHz`, what the list
 *  shows; `middleHz` and `wholeHz`, all that a look has to cover. */
export const GNSS_BANDS = [
  { class: "gps", hz: 1575.42e6, widthHz: 2.046e6, middleHz: 1575.42e6, wholeHz: 2.046e6 },
  { class: "beidou", hz: 1561.098e6, widthHz: 2.046e6, middleHz: 1561.098e6, wholeHz: 2.046e6 },
  { class: "glonass", hz: 1602e6, widthHz: 1.022e6, middleHz: 1601.71875e6, wholeHz: 8.4e6 },
] as const;
export type GnssBand = (typeof GNSS_BANDS)[number];

/** Captures that hold a whole band, for a radio whose rate for narrow signals is `rate` and that can (`wide`) capture
 *  more: GPS and BeiDou in one, a little off its centre; GLONASS's fourteen channels in one or three at a time. */
export function gnssCaptures(band: GnssBand, rate: number, wide: boolean): { centerHz: number; sampleRate: number; freqHz: number; widthHz: number }[] {
  if (band.class !== "glonass") return [{ centerHz: band.hz + Math.max(0, Math.min(0.5e6, rate / 2 - 1.1e6)), sampleRate: rate, freqHz: band.hz, widthHz: band.wholeHz }];
  if (wide) return [{ centerHz: band.middleHz, sampleRate: 12e6, freqHz: band.middleHz, widthHz: band.wholeHz }];
  return [-6, -3, 0, 3, 6].map((k) => {
    const hz = band.hz + k * 562_500;
    return { centerHz: hz + 25e3, sampleRate: rate, freqHz: hz, widthHz: band.wholeHz / 4 };
  });
}

/** Whose corrections a geostationary satellite sends, by its number, where that is known. */
const SBAS: Record<number, string> = { 121: "EGNOS", 123: "EGNOS", 136: "EGNOS", 131: "WAAS", 133: "WAAS", 135: "WAAS" };

/** Navigation satellites of a band: those of the latest look, strongest first, and every one found here ("G12"; a number
 *  alone, from before the other systems, is GPS's). */
export type GnssHeard = { satellites: GnssSatellite[]; seen: (string | number)[]; at: number };

const GNSS_SYSTEMS: [GnssSystem, name: string, letter: string][] = [
  ["gps", "GPS", "G"],
  ["galileo", "Galileo", "E"],
  ["beidou", "BeiDou", "C"],
  ["glonass", "GLONASS", "R"],
  ["qzss", "QZSS", "J"],
  ["sbas", "SBAS", "S"],
];
const systemOf = (s: GnssSatellite) => GNSS_SYSTEMS.find(([id]) => id === (s.system ?? "gps"))!;
const gnssId = (s: GnssSatellite) => systemOf(s)[2] + s.prn;

/** "GPS 12", "EGNOS 123", "Channel −4". */
export function gnssName(s: GnssSatellite): string {
  if (s.system === "glonass") return tr("Channel {n}", { n: s.prn < 0 ? `−${-s.prn}` : s.prn });
  return `${(s.system === "sbas" && SBAS[s.prn]) || systemOf(s)[1]} ${s.prn}`;
}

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

/** The captures of one look come within this (ms). */
const ONE_LOOK_MS = 30_000;

/** The sky changes over minutes: the latest look's satellites replace the ones before, and join those found here. A look
 *  may take several captures, each with other satellites. */
export function mergeGnss(old: GnssHeard | undefined, r: GnssSky, now: number): GnssHeard {
  const before = old && now - old.at < ONE_LOOK_MS ? old.satellites.filter((o) => !r.satellites.some((s) => gnssId(s) === gnssId(o))) : [];
  const seen = [...(old?.seen ?? []).map((s) => (typeof s === "number" ? `G${s}` : s)), ...r.satellites.map(gnssId)];
  return {
    satellites: [...before, ...r.satellites].sort((a, b) => b.cn0_db - a.cn0_db),
    seen: [...new Set(seen)].sort((a, b) => a.localeCompare(b, "en", { numeric: true })),
    at: now,
  };
}
