// Digital selective calling (dsp/src/dsc.rs, dsc_live.rs): which ships and coast stations call whom, and where a ship in
// distress is. Captures hear it on VHF channel 70 and keep it with the signal; the monitor hears medium and short waves
// too, and keeps it with the visit.
import { formatFreq } from "./bands.ts";
import { num, tr } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { DscCall, DscReport, DscSummary } from "./radio/protocol.ts";

const CHANNEL_70_HZ = 156.525e6;
/** Where a monitor listens: channel 70, and the bands of medium and short waves that ships watch for distress, each by a
 *  frequency between the channels of ships and of coast stations. */
export const DSC_HZ = [CHANNEL_70_HZ, 2182e3, 4214e3, 6322e3, 8426e3, 12_617e3, 16_854e3];

/** "channel 70 (156.525 MHz)", "8 MHz". */
export const dscBand = (hz: number): string => (hz === CHANNEL_70_HZ ? `${tr("channel {ch}", { ch: 70 })} (${formatFreq(hz)})` : `${num(Math.floor(hz / 1e6), 0)} MHz`);

/** Calls heard here, each with when it was last heard (ms) and how many captures heard it. */
export type DscHeard = { calls: (DscCall & { seen: number; count: number })[]; at: number };

const KEEP = 30;

const callKey = (c: DscCall) => [c.from, c.to, c.format, c.category, c.telecommand, c.channel, c.distress_of, c.working_hz?.join()].join("|");

/** Adds a capture's calls to what was heard here before; the same call again only moves its time. */
export function mergeDsc(old: DscHeard | undefined, r: DscReport, now: number): DscHeard {
  const by = new Map((old?.calls ?? []).map((c) => [callKey(c), c]));
  for (const c of r.calls) {
    const k = callKey(c);
    by.set(k, { ...c, count: (by.get(k)?.count ?? 0) + 1, seen: Math.round(now - Math.max(0, r.seconds - c.at_s) * 1000) });
  }
  return { calls: [...by.values()].sort((a, b) => b.seen - a.seen).slice(0, KEEP), at: now };
}

/** A call that a monitor heard, or the same one several times in a row; times in ms since the epoch. */
export type DscSaved = Omit<DscCall, "at_s"> & { hz: number; first: number; last: number };

const KEEP_SAVED = 300;
/** The same call this soon after is the same one still trying. */
const AGAIN_MS = 10 * 60_000;

const sameCall = (a: DscSaved, b: DscSaved) =>
  a.hz === b.hz && a.eos === b.eos && callKey({ ...a, at_s: 0 }) === callKey({ ...b, at_s: 0 }) && a.first - b.last < AGAIN_MS && b.first - a.last < AGAIN_MS;

/** Two lists as one, the latest first. */
export function joinDsc(old: DscSaved[], now: DscSaved[]): DscSaved[] {
  const out = [...old];
  for (const c of now) {
    const i = out.findIndex((o) => sameCall(o, c));
    if (i < 0) out.push(c);
    else out[i] = { ...(c.last >= out[i].last ? c : out[i]), first: Math.min(out[i].first, c.first), last: Math.max(out[i].last, c.last) };
  }
  return out.sort((a, b) => b.last - a.last || a.hz - b.hz).slice(0, KEEP_SAVED);
}

/** Adds what a stream that began at `startedAt` gave so far; the rest may be there already. */
export function addDsc(old: DscSaved[] | undefined, now: Pick<DscSummary, "calls">, startedAt: number): DscSaved[] {
  return joinDsc(old ?? [], now.calls.map(({ at_s, ...c }) => ({ ...c, hz: c.hz ?? CHANNEL_70_HZ, first: Math.round(startedAt + at_s * 1000), last: Math.round(startedAt + at_s * 1000) })));
}

/** Somebody asks for help, or a coast station passes it on or answers it. */
export const isDistress = (c: Pick<DscCall, "format" | "category" | "telecommand">) => (c.format === 112 || c.category === 112) && c.telecommand !== 118;

/** A ship's MMSI as it is, a coast station's (00 in front) said so. */
export const station = (mmsi: string) => (mmsi.startsWith("00") ? tr("coast station {mmsi}", { mmsi }) : mmsi);

const CATEGORY: Record<number, () => string> = { 108: () => tr("safety"), 110: () => tr("urgency"), 112: () => tr("distress") };

/** Why a ship calls for help (M.493, table A1-3). */
const NATURES: Record<number, () => string> = {
  100: () => tr("fire"),
  101: () => tr("flooding"),
  102: () => tr("collision"),
  103: () => tr("aground"),
  104: () => tr("listing"),
  105: () => tr("sinking"),
  106: () => tr("disabled and adrift"),
  108: () => tr("abandoning ship"),
  109: () => tr("piracy"),
  110: () => tr("man overboard"),
};

const khz = (hz: number) => `${num(hz / 1e3, hz % 1e3 ? 1 : 0)} kHz`;

/** A place as ships give it, to a minute: "10°30′ S, 120°15′ W". */
export function position(lat: number, lon: number): string {
  const angle = (v: number, side: string) => {
    const minutes = Math.round(Math.abs(v) * 60);
    return `${Math.floor(minutes / 60)}°${String(minutes % 60).padStart(2, "0")}′ ${side}`;
  };
  return `${angle(lat, lat < 0 ? "S" : "N")}, ${angle(lon, lon < 0 ? "W" : "E")}`;
}

/** "→ 211999902, channel 72", "all ships, safety, channel 16". `home`: where the receiver is, when it is known. */
export function dscFacts(c: Omit<DscCall, "at_s">, home: { lat: number; lon: number } | null = null): string[] {
  const at = c.lat != null && c.lon != null ? { lat: c.lat, lon: c.lon } : null;
  const o = home && at && offset(home, at);
  const to =
    c.format === 112 ? tr("distress alert") : c.format === 116 ? tr("all ships") : c.format === 102 ? tr("ships in an area") : c.to && `→ ${station(c.to)}`;
  return [
    to,
    c.category !== null && CATEGORY[c.category]?.(),
    c.distress_of && tr("ship in distress: {mmsi}", { mmsi: c.distress_of }),
    c.nature !== null && NATURES[c.nature]?.(),
    at && (c.utc ? tr("{place} at {time} UTC", { place: position(at.lat, at.lon), time: c.utc }) : position(at.lat, at.lon)),
    o && tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }),
    c.telecommand === 118 && (c.eos === 122 ? tr("answer to a test") : tr("test")),
    c.telecommand === 121 && !at && tr("asks where it is"),
    c.channel !== null && tr("channel {ch}", { ch: c.channel }),
    c.working_hz?.length && c.working_hz.map(khz).join(" / "),
  ].filter((v): v is string => !!v);
}
