// Distress beacons heard in a visit (Cospas-Sarsat, dsp/src/sarsat.rs): whose they are and where. They call the rescue
// satellites, in the clear, for whoever can hear. Recognition and the monitor add to the same list; mostly the monitor, as
// a beacon sends for half a second every 50.
import { flagName } from "./ais.ts";
import { position } from "./dsc.ts";
import { tr } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { SarsatBeacon, SarsatSummary } from "./radio/protocol.ts";

/** The middle of the beacons' band, 406.0-406.1 MHz, the same all over the world. */
export const SARSAT_HZ = 406.05e6;

/** The band in one narrow capture, for as long as a beacon takes to come round again (47.5–52.5 s). */
export const SARSAT = { hz: SARSAT_HZ, sampleRate: 125_000, seconds: 54 };

/** A flash in the beacons' band, as far as the sweep's bins (~100 kHz) can tell. */
export const isSarsat = (s: { freq: number; freq_lo: number; freq_hi: number; kind: string }) =>
  s.kind !== "continuous" && Math.abs(s.freq - SARSAT_HZ) < 100e3 && s.freq_hi - s.freq_lo <= 400e3;

/** A beacon, and what its last message said; times in ms since the epoch. */
export type BeaconSaved = SarsatBeacon & { hz: number; first: number; last: number };

const KEEP = 100;

/** A self-test and an alert of the same beacon are two things. */
const same = (a: BeaconSaved, b: BeaconSaved) => a.id === b.id && a.test === b.test;

/** One beacon in two states. A message whose second half was lost has a rough position, or none, and stands on what an
 *  earlier one said. */
function both(a: BeaconSaved, b: BeaconSaved): BeaconSaved {
  const [old, now] = b.last >= a.last ? [a, b] : [b, a];
  const rough = !now.cancelled && (now.within_m ?? Infinity) > (old.within_m ?? Infinity);
  return {
    ...now,
    ...(rough && { lat: old.lat, lon: old.lon, within_m: old.within_m }),
    operator: now.operator ?? old.operator,
    first: Math.min(old.first, now.first),
  };
}

/** Two lists as one, the latest first. */
export function joinSarsat(old: BeaconSaved[], now: BeaconSaved[]): BeaconSaved[] {
  const out = [...old];
  for (const b of now) {
    const i = out.findIndex((o) => same(o, b));
    if (i < 0) out.push(b);
    else out[i] = both(out[i], b);
  }
  return out.sort((a, b) => b.last - a.last).slice(0, KEEP);
}

/** Adds what a stream that began at `startedAt` gave so far; the rest may be there already. */
export function addSarsat(old: BeaconSaved[] | undefined, now: Pick<SarsatSummary, "beacons">, startedAt: number): BeaconSaved[] {
  const ms = (t: number) => Math.round(startedAt + t * 1000);
  return joinSarsat(old ?? [], now.beacons.map(({ first_s, last_s, bursts: _, db: __, ...b }) => ({ ...b, first: ms(first_s), last: ms(last_s) })));
}

/** Somebody asks for help with it, as far as the message says. */
export const isAlert = (b: SarsatBeacon) => !b.test && !b.cancelled && b.kind !== "reference";

/** A person's, or one that doesn't say what it is on: they come without a number and a position. */
export const isPersonal = (b: SarsatBeacon) => b.kind === null || b.kind === "plb";

/** Who it belongs to, or else its number. */
export const beaconName = (b: SarsatBeacon): string => (isPersonal(b) ? (b.kind ? "PLB" : "406 MHz") : b.call ?? b.registration ?? (b.mmsi && `MMSI ${b.mmsi}`) ?? (b.icao && `ICAO ${b.icao}`) ?? b.id);

const KINDS: Record<string, () => string> = {
  epirb: () => tr("ship's beacon (EPIRB)"),
  elt: () => tr("aircraft's beacon (ELT)"),
  plb: () => tr("personal beacon (PLB)"),
  ssas: () => tr("a ship's silent alarm"),
  reference: () => tr("reference transmitter"),
};

const NATURES: Record<string, () => string> = {
  fire: () => tr("fire"),
  flooding: () => tr("flooding"),
  collision: () => tr("collision"),
  grounding: () => tr("aground"),
  listing: () => tr("listing"),
  sinking: () => tr("sinking"),
  disabled: () => tr("disabled and adrift"),
  abandoning: () => tr("abandoning ship"),
  medical: () => tr("medical help needed"),
};

export const beaconKind = (b: SarsatBeacon): string => (b.kind && KINDS[b.kind]?.()) ?? tr("distress beacon");

export function beaconState(b: SarsatBeacon): string | null {
  if (b.cancelled) return tr("called off");
  if (b.test) return tr("self-test");
  return isAlert(b) ? tr("alert") : null;
}

function altitude([from, to]: [number, number | null]): string {
  if (to === null) return tr("altitude over {alt} m", { alt: from });
  return tr("altitude {alt} m", { alt: `${from}–${to}` });
}

/** What it is, whose, and what happened. */
export function beaconFacts(b: SarsatBeacon): string[] {
  return [
    beaconKind(b),
    flagName(b.mid * 1e6),
    ...b.nature.map((n) => NATURES[n]?.()),
    b.operator && tr("operator {name}", { name: b.operator }),
    b.altitude_m && altitude(b.altitude_m),
    b.withheld && tr("sends its position"),
    b.automatic === true && tr("switched on by itself"),
    b.automatic === false && tr("switched on by hand"),
  ].filter((v): v is string => !!v);
}

/** Where it says it is. `home`: where the receiver is, when it is known. */
export function beaconPlace(b: SarsatBeacon, home: { lat: number; lon: number } | null = null): string | null {
  if (b.lat === null || b.lon === null) return null;
  const o = home && offset(home, { lat: b.lat, lon: b.lon });
  const fine = (b.within_m ?? 0) < 1000;
  return [
    fine ? tr("at {lat}, {lon}", { lat: b.lat.toFixed(4), lon: b.lon.toFixed(4) }) : `${position(b.lat, b.lon)} ±${formatDistance(b.within_m!)}`,
    o && tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }),
  ].filter(Boolean).join(", ");
}
