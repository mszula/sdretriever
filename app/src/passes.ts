// Satellites whose passes are worth waiting for, and when they come. The orbits are CelesTrak's, the only thing this
// asks of the outside, and only after the user has asked for the passes. The request says which satellites, not where the
// listener is: that stays here, and so does the counting (orbits.ts).
import { locatorPlace } from "./hams.ts";
import { greenwich, lookFrom, motionOf, parseElements, passesOver, type Elements, type Look, type Pass, type Place } from "./orbits.ts";
import { ORBITS } from "./project.ts";

export type Satellite = {
  /** Its number in the catalogue. */
  id: number;
  name: string;
  hz: number;
  /** Another frequency it may be on instead. */
  otherHz?: number;
  /** What is received: pictures (Meteor's LRPT), radio amateurs' packets (APRS), their voices in FM, or pictures that a
   *  satellite of theirs sends as sound (SSTV). */
  use: "pictures" | "packets" | "voice" | "sstv";
};

/** The ones the app can receive that the SatNOGS database of transmitters listed as active on 2026-12-30; of those with
 *  SSTV, the ones whose pictures its stations received that month. */
export const SATELLITES: Satellite[] = [
  { id: 57166, name: "Meteor-M N2-3", hz: 137.9e6, otherHz: 137.1e6, use: "pictures" },
  { id: 59051, name: "Meteor-M N2-4", hz: 137.9e6, otherHz: 137.1e6, use: "pictures" },
  { id: 25544, name: "ISS", hz: 145.825e6, use: "packets" },
  { id: 27607, name: "SO-50", hz: 436.795e6, use: "voice" },
  { id: 43017, name: "AO-91", hz: 145.96e6, use: "voice" },
  { id: 57172, name: "UmKA-1", hz: 437.625e6, use: "sstv" },
  { id: 59112, name: "SONATE-2", hz: 145.88e6, use: "sstv" },
  { id: 67287, name: "Luca", hz: 437.18e6, use: "sstv" },
  { id: 67290, name: "SakhaCube-Cholbon", hz: 437.35e6, use: "sstv" },
  { id: 67291, name: "QMR-KWT 2", hz: 436.95e6, use: "sstv" },
];

export const satellite = (id: number): Satellite | undefined => SATELLITES.find((s) => s.id === id);

/** What the user set and what came from CelesTrak, kept together in the browser. */
export type PassPlan = {
  /** The user asked for the passes. */
  on: boolean;
  /** Meteor's pictures are received whenever one passes. */
  auto: boolean;
  /** Where the listener is, as typed, for those who keep the browser's location off. */
  place: string;
  elements: Elements[];
  /** When the elements came, ms since the epoch; 0: never. */
  at: number;
};
export const NO_PLAN: PassPlan = { on: false, auto: false, place: "", elements: [], at: 0 };

export function readPlan(json: string | null): PassPlan {
  try {
    const p = JSON.parse(json ?? "{}") as Partial<PassPlan>;
    return { on: p.on === true, auto: p.auto === true, place: typeof p.place === "string" ? p.place : "", elements: Array.isArray(p.elements) ? p.elements : [], at: Number(p.at) || 0 };
  } catch {
    return NO_PLAN;
  }
}

/** New elements come out a few times a day, and a day makes seconds of difference. */
export const FRESH_MS = 24 * 3_600_000;
/** Older than this they may be minutes off. */
export const STALE_MS = 14 * 24 * 3_600_000;
/** CelesTrak asks to be left alone for a quarter of an hour after an error. */
export const REST_MS = 15 * 60_000;

/** The elements of all the satellites. After any answer but a good one nothing more is asked: CelesTrak wants it so. */
export async function loadElements(get: (url: string) => Promise<Pick<Response, "ok" | "status" | "text">>): Promise<Elements[]> {
  const out: Elements[] = [];
  for (const { id } of SATELLITES) {
    const r = await get(ORBITS + id);
    if (!r.ok) throw new Error(`CelesTrak answered ${r.status}`);
    out.push(...parseElements(await r.text()).filter((e) => e.id === id));
  }
  if (!out.length) throw new Error("CelesTrak sent no orbits");
  return out;
}

/** "51.5, 0", "51,5 0,1" as some languages write it, or a locator such as JO01; null when it is none of them, or could be
 *  read in two ways ("51,5"). */
export function readPlace(text: string): Place | null {
  const t = text.trim();
  const m = /^(-?\d+(?:\.\d+)?)(?:\s*;\s*|,?\s+)(-?\d+(?:\.\d+)?)$/.exec(t) ?? /^(-?\d+\.\d+),(-?\d+(?:\.\d+)?)$/.exec(t) ?? /^(-?\d+(?:,\d+)?)(?:\s*;\s*|,?\s+)(-?\d+(?:,\d+)?)$/.exec(t);
  if (!m) return locatorPlace(t);
  const [lat, lon] = [m[1], m[2]].map((x) => Number(x.replace(",", ".")));
  return Math.abs(lat) <= 90 && Math.abs(lon) <= 180 ? { lat, lon } : null;
}

/** Made-up elements of a satellite that goes north right over a place at `at`: what the demo shows instead of asking. */
export function madeUp(id: number, place: Place, at: number): Elements {
  const iss = id === 25544;
  const inc = iss ? 51.6 : 98.6;
  const [i, lat] = [(inc * Math.PI) / 180, (place.lat * Math.PI) / 180];
  // how far along its orbit it is there, from where it crosses the equator
  const u = Math.asin(Math.max(-1, Math.min(1, Math.sin(lat) / Math.sin(i))));
  const node = greenwich(at) + (place.lon * Math.PI) / 180 - Math.atan2(Math.cos(i) * Math.sin(u), Math.cos(u));
  const deg = (x: number) => (((x * 180) / Math.PI) % 360 + 360) % 360;
  return { id, name: satellite(id)?.name ?? "", at, motion: iss ? 15.5 : 14.24, ecc: 0.0005, inc, node: deg(node), perigee: 0, anomaly: deg(u), drag: 0 };
}

/** The demo's satellites, the first over the place in two minutes and the others later. */
export const madeUpSky = (place: Place, now: number): Elements[] =>
  SATELLITES.map((s, k) => madeUp(s.id, place, now + [2, 50, 24, 160, 250, 130, 210, 320, 340, 380][k] * 60_000));

export type SatellitePass = Pass & { satellite: Satellite };

/** A pass lower than this is behind houses and trees. */
const LEAST_DEG = 15;
/** From here up a satellite is heard. */
export const HEARD_DEG = 5;
const AHEAD_MS = 24 * 3_600_000;

let last: { key: string; passes: SatellitePass[] } = { key: "", passes: [] };

/** The passes of the next day, the nearest first, those that are on now among them. */
export function nextPasses(elements: Elements[], place: Place, now: number): SatellitePass[] {
  // counted afresh every quarter of an hour, and when the place or the orbits change
  const from = Math.floor(now / 900_000) * 900_000;
  const key = JSON.stringify([from, place, elements.map((e) => [e.id, e.at])]);
  if (last.key !== key) {
    const passes = elements.flatMap((e) => {
      const s = satellite(e.id);
      return s ? passesOver(place, e, from, from + AHEAD_MS, LEAST_DEG).map((p) => ({ ...p, satellite: s })) : [];
    });
    last = { key, passes: passes.sort((a, b) => a.rise - b.rise) };
  }
  return last.passes.filter((p) => p.set > now);
}

/** How a satellite is seen now. */
export function lookNow(elements: Elements[], id: number, place: Place, now: number): Look | null {
  const e = elements.find((x) => x.id === id);
  const motion = e && motionOf(e);
  return motion ? lookFrom(place, motion)(now) : null;
}
