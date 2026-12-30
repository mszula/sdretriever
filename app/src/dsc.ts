// Digital selective calling on VHF channel 70 (dsp/src/dsc.rs): which ships and coast stations call whom, kept over
// captures, and where a ship in distress is.
import { tr } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { DscCall, DscReport } from "./radio/protocol.ts";

/** Calls heard here, each with when it was last heard (ms) and how many captures heard it. */
export type DscHeard = { calls: (DscCall & { seen: number; count: number })[]; at: number };

const KEEP = 30;

const callKey = (c: DscCall) => [c.from, c.to, c.format, c.category, c.telecommand, c.channel].join("|");

/** Adds a capture's calls to what was heard here before; the same call again only moves its time. */
export function mergeDsc(old: DscHeard | undefined, r: DscReport, now: number): DscHeard {
  const by = new Map((old?.calls ?? []).map((c) => [callKey(c), c]));
  for (const c of r.calls) {
    const k = callKey(c);
    by.set(k, { ...c, count: (by.get(k)?.count ?? 0) + 1, seen: Math.round(now - Math.max(0, r.seconds - c.at_s) * 1000) });
  }
  return { calls: [...by.values()].sort((a, b) => b.seen - a.seen).slice(0, KEEP), at: now };
}

/** A ship's MMSI as it is, a coast station's (00 in front) said so. */
export const station = (mmsi: string) => (mmsi.startsWith("00") ? tr("coast station {mmsi}", { mmsi }) : mmsi);

const CATEGORY: Record<number, () => string> = { 108: () => tr("safety"), 110: () => tr("urgency"), 112: () => tr("distress") };

/** A place as ships give it, to a minute: "10°30′ S, 120°15′ W". */
export function position(lat: number, lon: number): string {
  const angle = (v: number, side: string) => {
    const minutes = Math.round(Math.abs(v) * 60);
    return `${Math.floor(minutes / 60)}°${String(minutes % 60).padStart(2, "0")}′ ${side}`;
  };
  return `${angle(lat, lat < 0 ? "S" : "N")}, ${angle(lon, lon < 0 ? "W" : "E")}`;
}

/** "→ 211999902, channel 72", "all ships, safety, channel 16". `home`: where the receiver is, when it is known. */
export function dscFacts(c: DscCall, home: { lat: number; lon: number } | null = null): string[] {
  const at = c.lat != null && c.lon != null ? { lat: c.lat, lon: c.lon } : null;
  const o = home && at && offset(home, at);
  const to =
    c.format === 112 ? tr("distress alert") : c.format === 116 ? tr("all ships") : c.format === 102 ? tr("ships in an area") : c.to && `→ ${station(c.to)}`;
  return [
    to,
    c.category !== null && CATEGORY[c.category]?.(),
    c.distress_of && tr("ship in distress: {mmsi}", { mmsi: c.distress_of }),
    at && (c.utc ? tr("{place} at {time} UTC", { place: position(at.lat, at.lon), time: c.utc }) : position(at.lat, at.lon)),
    o && tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }),
    c.telecommand === 118 && tr("test"),
    c.channel !== null && tr("channel {ch}", { ch: c.channel }),
  ].filter((v): v is string => !!v);
}
