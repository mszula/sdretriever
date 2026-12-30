// What is worth telling at once by what it says, not by its kind (announce.ts): somebody calls for help, a warning went to
// the public, a drone is in the air. The first two always go to the journal, and the system notifies of what the user chose
// in the settings.
import { cellMessages, mergePages } from "./bulletins.ts";
import { dscFacts } from "./dsc.ts";
import { droneFacts, droneName } from "./drones.ts";
import { tr } from "./i18n.ts";
import type { Drone, Identified } from "./radio/protocol.ts";
import { formatFreq } from "./bands.ts";
import { beaconFacts, beaconName, inDistress } from "./sarsat.ts";

export type AlertKind = "distress" | "warning" | "drone";

export const ALERT_KINDS: { kind: AlertKind; label: () => string; hint?: () => string }[] = [
  { kind: "distress", label: () => tr("Calls for help"), hint: () => tr("Distress beacons and ships' distress calls, without tests.") },
  { kind: "warning", label: () => tr("Public warnings"), hint: () => tr("From mobile networks, and from North American radio while you listen to it. Without tests.") },
  { kind: "drone", label: () => tr("Drones") },
];

export const isAlertKind = (k: unknown): k is AlertKind => ALERT_KINDS.some((a) => a.kind === k);

/** `key` says which one it is, however many times it comes. */
export type Alert = { kind: AlertKind; key: string; title: string; text: string };

/** The kinds that the journal keeps by themselves; of the others it has the signal anyway. */
export const inJournal = (a: Alert) => a.kind === "distress" || a.kind === "warning";

/** What one capture's reading has to tell. */
export function alertsIn(r: Partial<Pick<Identified, "sarsat" | "homing" | "channel_hz" | "dsc" | "broadcasts" | "ble" | "wifi">>, now: number): Alert[] {
  const drone = (d: Drone | null | undefined, address: string): Alert[] =>
    d ? [{ kind: "drone", key: `drone ${d.id ?? address}`, title: droneName(d), text: droneFacts(d, null).join(", ") }] : [];
  const beacons = (r.sarsat?.beacons ?? []).filter(inDistress);
  // a distress call, or a coast station passing one on
  const calls = (r.dsc?.calls ?? []).filter((c) => (c.format === 112 || c.category === 112) && c.telecommand !== 118);
  const warnings = cellMessages(mergePages(undefined, r.broadcasts, now)).filter((m) => m.kind === "alert");
  const all: Alert[] = [
    ...beacons.map((b): Alert => ({ kind: "distress", key: `sarsat ${beaconName(b)} ${b.country}`, title: tr("Call for help"), text: [beaconName(b), ...beaconFacts(b)].join(", ") })),
    ...(r.homing?.distress ? [{ kind: "distress" as const, key: "homing", title: tr("Call for help"), text: `${tr("Homing signal of a distress beacon")}, ${formatFreq(r.channel_hz ?? 121.5e6, 1)}` }] : []),
    ...calls.map((c): Alert => ({ kind: "distress", key: `dsc ${c.distress_of ?? c.from}`, title: tr("Call for help"), text: [c.from, ...dscFacts(c)].join(", ") })),
    ...warnings.map((m): Alert => ({ kind: "warning", key: `cell ${m.key}`, title: tr("Public warning"), text: m.text })),
    ...(r.wifi?.networks ?? []).flatMap((n) => drone(n.drone, n.bssid)),
    ...(r.ble?.devices ?? []).flatMap((d) => drone(d.drone, d.address)),
  ];
  return all.filter((a, i) => all.findIndex((b) => b.key === a.key) === i);
}
