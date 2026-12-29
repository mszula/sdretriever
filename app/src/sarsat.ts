// Distress beacons on 406 MHz (dsp/src/sarsat.rs), which the satellites of COSPAS-SARSAT listen for: of ships (EPIRB),
// aircraft (ELT) and people (PLB). What they said, kept over captures.
import { countryOfMid } from "./ais.ts";
import { position } from "./dsc.ts";
import { tr, trn } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { SarsatBeacon, SarsatReport } from "./radio/protocol.ts";

/** The band, the same everywhere, and nothing else in it. */
const BAND: [number, number] = [406.0e6, 406.1e6];
/** Its middle and its width in one narrow capture, for as long as a beacon takes to come round again (47.5–52.5 s). */
export const SARSAT = { hz: 406.05e6, sampleRate: 125_000, seconds: 54 };

/** A flash in the beacons' band, as far as the sweep's bins (~100 kHz) can tell. */
export const isSarsat = (s: { freq: number; freq_lo: number; freq_hi: number; kind: string }) =>
  s.kind !== "continuous" && s.freq > BAND[0] - 50e3 && s.freq < BAND[1] + 50e3 && s.freq_hi - s.freq_lo <= 400e3;

/** Beacons heard here, each with its last message, when that was (ms) and how many captures heard it. */
export type SarsatHeard = { beacons: (SarsatBeacon & { seen: number; count: number })[]; at: number };

const KEEP = 20;

const beaconKey = (b: SarsatBeacon) => [b.beacon, b.country, b.owner?.value ?? Math.round(b.freq_hz / 1e3)].join("|");

export function mergeSarsat(old: SarsatHeard | undefined, r: SarsatReport, now: number): SarsatHeard {
  const by = new Map((old?.beacons ?? []).map((b) => [beaconKey(b), b]));
  for (const b of r.beacons) {
    const k = beaconKey(b);
    by.set(k, { ...b, count: (by.get(k)?.count ?? 0) + 1, seen: Math.round(now - Math.max(0, r.seconds - b.at_s) * 1000) });
  }
  return { beacons: [...by.values()].sort((a, b) => b.seen - a.seen).slice(0, KEEP), at: now };
}

/** "EPIRB 211999902", "PLB". */
export function beaconName(b: SarsatBeacon): string {
  return [b.beacon?.toUpperCase() ?? tr("Beacon"), b.owner?.value].filter(Boolean).join(" ");
}

const ALERT: Record<SarsatBeacon["alert"], () => string> = {
  distress: () => tr("distress alert"),
  self_test: () => tr("self-test"),
  test: () => tr("test"),
  calibration: () => tr("the system's own beacon"),
  security: () => tr("ship under attack"),
  cancelled: () => tr("alert cancelled"),
};

const EMERGENCY: Record<SarsatBeacon["emergency"][number], () => string> = {
  fire: () => tr("fire"),
  flooding: () => tr("flooding"),
  collision: () => tr("collision"),
  grounding: () => tr("aground"),
  listing: () => tr("listing"),
  sinking: () => tr("sinking"),
  adrift: () => tr("adrift"),
  abandoning: () => tr("abandoning ship"),
  medical: () => tr("medical help needed"),
  disabled: () => tr("disabled"),
};

/** Whether somebody may need help. */
export const inDistress = (b: SarsatBeacon) => b.alert === "distress" || b.alert === "security";

/** "distress alert, sinking, Germany, 54°42′ N, 12°24′ E". `home`: where the receiver is, when it is known. */
export function beaconFacts(b: SarsatBeacon, home: { lat: number; lon: number } | null = null): string[] {
  const at = b.lat !== null && b.lon !== null ? { lat: b.lat, lon: b.lon } : null;
  const o = home && at && offset(home, at);
  return [
    ALERT[b.alert](),
    ...b.emergency.map((e) => EMERGENCY[e]()),
    countryOfMid(b.country),
    at ? position(at.lat, at.lon) : b.placed && tr("sends its position"),
    o && tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }),
    b.altitude_m && (b.altitude_m[1] === null ? tr("above {m} m", { m: b.altitude_m[0] }) : tr("{lo}–{hi} m up", { lo: b.altitude_m[0], hi: b.altitude_m[1] })),
    b.homing && tr("also on 121.5 MHz"),
    b.acknowledged && tr("received by the satellites"),
  ].filter((v): v is string => !!v);
}

export const burstsText = (n: number, beacons: number) => `${trn(n, "{n} burst", "{n} bursts")}, ${trn(beacons, "{n} distress beacon", "{n} distress beacons")}`;
