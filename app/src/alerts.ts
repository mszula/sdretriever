// What is worth telling at once by what it says, not by its kind (announce.ts): somebody calls for help, a warning went to
// the public, a drone is in the air. The first two always go to the journal, and the system notifies of what the user chose
// in the settings.
import { aircraftAlarm, aircraftCategory, inEmergency } from "./aircraft.ts";
import { flagName, isBeacon, mmsiText, shipKind } from "./ais.ts";
import { cellMessages, mergePages, radioText, stationName } from "./bulletins.ts";
import { warningText, warnsHere } from "./dab.ts";
import { dscFacts, isDistress, position } from "./dsc.ts";
import { droneFacts, droneName, droneOf, isDrone } from "./drones.ts";
import { tr } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { Aircraft, AisSummary, DabService, DabWarning, Drone, DscCall, Identified, RdsStation, SarsatBeacon } from "./radio/protocol.ts";
import { formatFreq } from "./bands.ts";
import { beaconFacts, beaconName } from "./sarsat.ts";

export type AlertKind = "distress" | "warning" | "drone";

export const ALERT_KINDS: { kind: AlertKind; label: () => string; hint?: () => string }[] = [
  { kind: "distress", label: () => tr("Calls for help"), hint: () => tr("Distress beacons, ships' distress calls and aircraft in an emergency, without tests.") },
  { kind: "warning", label: () => tr("Public warnings"), hint: () => tr("From mobile networks, DAB and FM stations, and from North American radio while you listen to it. Without tests.") },
  { kind: "drone", label: () => tr("Drones") },
];

export const isAlertKind = (k: unknown): k is AlertKind => ALERT_KINDS.some((a) => a.kind === k);

/** `key` says which one it is, however many times it comes. `quiet`: for the journal only, as it concerns another place. */
export type Alert = { kind: AlertKind; key: string; title: string; text: string; quiet?: boolean };

type Point = { lat: number; lon: number };

/** The kinds that the journal keeps by themselves; of the others it has the signal anyway. */
export const inJournal = (a: Alert) => a.kind === "distress" || a.kind === "warning";

/** A distress beacon, from a capture or a monitor. */
export const beaconAlert = (b: SarsatBeacon): Alert => ({ kind: "distress", key: `sarsat ${b.id}`, title: tr("Call for help"), text: [beaconName(b), ...beaconFacts(b)].join(", ") });

/** A distress call, or a coast station passing one on or answering it, from a capture or a monitor. */
export const dscAlerts = (calls: DscCall[]): Alert[] =>
  calls
    .filter(isDistress)
    .map((c) => ({ kind: "distress", key: `dsc ${c.distress_of ?? c.from}`, title: tr("Call for help"), text: [c.from, ...dscFacts(c)].join(", ") }));

/** Where it says it is, from here when that is known. */
function placeOf(at: { lat: number | null; lon: number | null }, home: Point | null): string | null {
  if (at.lat === null || at.lon === null) return null;
  const o = home && offset(home, { lat: at.lat, lon: at.lon });
  return o ? tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }) : position(at.lat, at.lon);
}

/** The rescue beacons among ships that are on for real: a test has another status. */
export const shipAlerts = ({ ships }: Pick<AisSummary, "ships">, home: Point | null): Alert[] =>
  ships
    .filter(({ last: s }) => isBeacon(s) && s.status === 14)
    .map(({ last: s }) => ({ kind: "distress", key: `ais ${s.mmsi}`, title: tr("Call for help"), text: [mmsiText(s.mmsi), shipKind(s), flagName(s.mmsi), placeOf(s, home)].filter(Boolean).join(", ") }));

/** Aircraft that say they are in an emergency. */
export const aircraftAlerts = (aircraft: Aircraft[], home: Point | null): Alert[] =>
  aircraft.filter(inEmergency).map((a) => ({
    kind: "distress",
    key: `aircraft ${a.icao}`,
    title: tr("Aircraft in an emergency"),
    text: [a.callsign || a.icao, aircraftAlarm(a), a.squawk && tr("squawk {code}", { code: a.squawk }), aircraftCategory(a), placeOf(a, home)].filter(Boolean).join(", "),
  }));

/** An FM station that warns the public: at once, and again when the text of the warning came whole. */
export const stationAlerts = (s: RdsStation | null | undefined): Alert[] =>
  s?.alarm ? [{ kind: "warning", key: `rds ${s.pi}${radioText(s) && " text"}`, title: tr("Public warning"), text: [stationName(s), radioText(s)].filter(Boolean).join(": ") }] : [];

/** What a DAB ensemble warns of. */
export const dabAlerts = (d: { ensemble_id: string | null; services: DabService[]; warnings?: DabWarning[] } | null | undefined, home: Point | null): Alert[] =>
  (d?.warnings ?? [])
    .filter((w) => w.stage !== "test")
    .map((w) => ({
      kind: "warning",
      key: ["dab", d!.ensemble_id, w.ensemble ?? w.subchannel, w.incident, w.stage === "critical" && "critical"].filter((v) => v != null && v !== false).join(" "),
      title: tr("Public warning"),
      text: warningText(w, d!.services, home),
      ...(warnsHere(w, home) === false && { quiet: true }),
    }));

/** What else one capture's reading has to tell. */
export function alertsIn(r: Partial<Pick<Identified, "homing" | "channel_hz" | "dsc" | "broadcasts" | "ble" | "ism" | "wifi" | "adsb" | "uat" | "rds" | "dab">>, now: number, home: Point | null = null): Alert[] {
  const drone = (d: Drone | null | undefined, address: string): Alert[] =>
    d ? [{ kind: "drone", key: `drone ${d.id ?? address}`, title: droneName(d), text: droneFacts(d, null).join(", ") }] : [];
  const warnings = cellMessages(mergePages(undefined, r.broadcasts, now)).filter((m) => m.kind === "alert");
  const all: Alert[] = [
    ...(r.homing?.distress ? [{ kind: "distress" as const, key: "homing", title: tr("Call for help"), text: `${tr("Distress beacon (homing)")}, ${formatFreq(r.channel_hz ?? 121.5e6, 1)}` }] : []),
    ...dscAlerts(r.dsc?.calls ?? []),
    ...warnings.map((m): Alert => ({ kind: "warning", key: `cell ${m.key}`, title: tr("Public warning"), text: m.text })),
    ...stationAlerts(r.rds),
    ...dabAlerts(r.dab, home),
    ...aircraftAlerts([...(r.adsb?.aircraft ?? []), ...(r.uat?.aircraft ?? [])], home),
    ...(r.wifi?.networks ?? []).flatMap((n) => drone(n.drone, n.bssid)),
    ...(r.ble?.devices ?? []).flatMap((d) => drone(d.drone, d.address)),
    ...(r.ism ?? []).filter(isDrone).flatMap((ev) => drone(droneOf(ev), String(ev.id))),
  ];
  return all.filter((a, i) => all.findIndex((b) => b.key === a.key) === i);
}
