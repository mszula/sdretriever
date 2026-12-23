// Pulse radars (dsp/src/radar.rs) and vehicles on 5.9 GHz (dsp/src/v2x.rs), as the cards and lists show them.
import { num, tr, trn } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { RadarReport, V2xReport, V2xStation } from "./radio/protocol.ts";

export type RadarHeard = RadarReport & { at: number };

/** The latest capture's reading. A turn of the antenna that an earlier capture measured stays when this one saw the
 *  beam only once. */
export function mergeRadar(old: RadarHeard | undefined, r: RadarReport, now: number): RadarHeard {
  const rotation = r.rotation_s ?? (old?.kind === r.kind ? old.rotation_s : null);
  return { ...r, rotation_s: rotation, slower_than_s: rotation === null ? r.slower_than_s : null, at: now };
}

/** "every 4.8 s", "slower than every 6 s", or null when the antenna did not turn this way. */
export function turnText(r: Pick<RadarReport, "rotation_s" | "slower_than_s">): string | null {
  if (r.rotation_s !== null) return tr("turns every {s} s", { s: num(r.rotation_s, 1) });
  if (r.slower_than_s !== null) return tr("turns slower than every {s} s", { s: Math.floor(r.slower_than_s) });
  return null;
}

/** "960 pulses/s, 5 intervals in turn". */
export function pulsesText(r: Pick<RadarReport, "prf_hz" | "pri_us" | "jittered">): string {
  const rate = tr("{n} pulses/s", { n: Math.round(r.prf_hz) });
  if (r.jittered) return `${rate}, ${tr("irregular")}`;
  return r.pri_us.length > 1 ? `${rate}, ${trn(r.pri_us.length, "{n} interval in turn", "{n} intervals in turn")}` : rate;
}

export function radarFacts(r: RadarReport): string[] {
  return [r.modes.length > 0 && tr("modes {list}", { list: r.modes.join(", ") }), turnText(r), pulsesText(r)].filter((x): x is string => !!x);
}

/** Vehicles and roadside units heard on one ITS channel: the latest capture's stations (their pseudonyms change, so
 *  captures cannot be added up), with the messages and warnings of all captures. */
export type V2xHeard = {
  standard: V2xReport["standard"];
  channel: number;
  stations: V2xStation[];
  messages: string[];
  warnings: { cause: number; sub: number; at: number }[];
  /** All captures together. */
  packets: number;
  at: number;
};

export function mergeV2x(old: V2xHeard | undefined, r: V2xReport, now: number): V2xHeard {
  const messages = [...new Set([...(old?.messages ?? []), ...r.stations.flatMap((s) => s.messages)])];
  const warnings = [...(old?.warnings ?? []).filter((w) => !r.warnings.some((n) => n.cause === w.cause && n.sub === w.sub)), ...r.warnings.map((w) => ({ ...w, at: now }))];
  return { standard: r.standard, channel: r.channel, stations: r.stations, messages, warnings: warnings.slice(-12), packets: (old?.packets ?? 0) + r.packets, at: now };
}

/** ETSI's station types, by how many there were. */
const KINDS: Record<number, (n: number) => string> = {
  1: (n) => trn(n, "{n} pedestrian", "{n} pedestrians"),
  2: (n) => trn(n, "{n} cyclist", "{n} cyclists"),
  3: (n) => trn(n, "{n} moped", "{n} mopeds"),
  4: (n) => trn(n, "{n} motorcycle", "{n} motorcycles"),
  5: (n) => trn(n, "{n} car", "{n} cars"),
  6: (n) => trn(n, "{n} bus", "{n} buses"),
  7: (n) => trn(n, "{n} van", "{n} vans"),
  8: (n) => trn(n, "{n} lorry", "{n} lorries"),
  9: (n) => trn(n, "{n} trailer", "{n} trailers"),
  10: (n) => trn(n, "{n} special vehicle", "{n} special vehicles"),
  11: (n) => trn(n, "{n} tram", "{n} trams"),
  15: (n) => trn(n, "{n} roadside unit", "{n} roadside units"),
};

/** "2 cars, 1 bus, 1 roadside unit". */
export function stationsText(stations: V2xStation[]): string {
  const by = new Map<number, number>();
  for (const s of stations) {
    const k = KINDS[s.kind] ? s.kind : 0;
    by.set(k, (by.get(k) ?? 0) + 1);
  }
  return [...by]
    .sort(([a], [b]) => (a === 0 ? 99 : a) - (b === 0 ? 99 : b))
    .map(([k, n]) => (k === 0 ? trn(n, "{n} station", "{n} stations") : KINDS[k](n)))
    .join(", ");
}

/** "car", "48 km/h north, 340 m west of you": the stations that said where they are, as they said it last. */
export function placedStations(stations: V2xStation[], home: { lat: number; lon: number } | null): { name: string; facts: string }[] {
  return stations.flatMap((s) => {
    const p = s.place;
    if (!p) return [];
    const o = home && offset(home, p);
    const moves = p.speed_kmh !== null && p.speed_kmh >= 1;
    return [{
      name: stationsText([s]),
      facts: [
        moves && (p.heading !== null ? tr("heading {direction} at {speed} km/h", { direction: compass(p.heading), speed: num(p.speed_kmh!) }) : tr("{speed} km/h", { speed: num(p.speed_kmh!) })),
        p.speed_kmh !== null && !moves && s.kind !== 15 && tr("standing"),
        o ? tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }) : tr("at {lat}, {lon}", { lat: p.lat.toFixed(4), lon: p.lon.toFixed(4) }),
      ].filter(Boolean).join(", "),
    }];
  });
}

/** What a DENM warns of, by ETSI's cause code. */
export function causeText(cause: number): string {
  switch (cause) {
    case 1: return tr("traffic jam");
    case 2: return tr("accident");
    case 3: return tr("roadworks");
    case 5: return tr("road closed");
    case 6: return tr("slippery road");
    case 9: return tr("bad road surface");
    case 10: return tr("obstacle on the road");
    case 11: return tr("animal on the road");
    case 12: return tr("people on the road");
    case 14: return tr("wrong-way driver");
    case 15: return tr("rescue work");
    case 17: return tr("extreme weather");
    case 18: return tr("poor visibility");
    case 19: return tr("heavy rain or snow");
    case 26: return tr("slow vehicle");
    case 27: return tr("end of a queue");
    case 91: return tr("broken-down vehicle");
    case 92: return tr("crashed vehicle");
    case 94: return tr("stopped vehicle");
    case 95: return tr("emergency vehicle approaching");
    case 96: return tr("dangerous bend");
    case 97: return tr("collision risk");
    case 98: return tr("red light ignored");
    default: return tr("warning {n}", { n: cause });
  }
}

/** The messages as the standards name them. */
const MESSAGES: Record<string, string> = { cam: "CAM", denm: "DENM", spat: "SPaT", map: "MAP", ivi: "IVI", cpm: "CPM", vam: "VAM", srem: "SREM", ssem: "SSEM", saem: "SAEM", poi: "POI", rtcm: "RTCM", bsm: "BSM", tim: "TIM", psm: "PSM", eva: "EVA", rsa: "RSA", ev_rsr: "EV-RSR", tistpg: "TISTPG", evcsn: "EVCSN" };
export const messagesText = (ms: string[]) => ms.map((m) => MESSAGES[m] ?? m.toUpperCase()).join(", ");

export function v2xFacts(v: V2xHeard): string[] {
  return [stationsText(v.stations), ...v.warnings.slice(-2).map((w) => causeText(w.cause))].filter((x) => !!x);
}

/** "ITS-G5, channel 180". */
export const v2xName = (v: Pick<V2xHeard, "standard" | "channel">) => `${v.standard}, ${tr("channel {ch}", { ch: v.channel })}`;
