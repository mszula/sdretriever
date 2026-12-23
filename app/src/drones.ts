// Drones by their Remote ID (dsp/src/remote_id.rs), which they broadcast in Wi-Fi beacons or over Bluetooth LE:
// who they are, how they fly and who flies them, in words.
import { num, tr } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { Drone } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";
import { quoted } from "./texts.ts";

type Point = { lat: number; lon: number };
export type HeardDrone = { key: string; drone: Drone; at: number; entry: Entry };

export const droneName = (d: Drone): string => (d.id && d.id_kind !== "session" ? tr("Drone {id}", { id: d.id }) : tr("Drone"));

/** ASTM F3411's aircraft types worth a word. */
function kindOf(n: number): string | null {
  switch (n) {
    case 1:
      return tr("aeroplane");
    case 2:
      return tr("multirotor or helicopter");
    case 4:
      return tr("vertical take-off aeroplane");
    case 6:
      return tr("glider");
    case 8:
    case 9:
      return tr("balloon");
    case 10:
      return tr("airship");
    default:
      return null;
  }
}

function statusOf(d: Drone): string | null {
  switch (d.status) {
    case "ground":
      return tr("on the ground");
    case "airborne":
      return tr("in flight");
    case "emergency":
      return tr("emergency");
    case "failure":
      return tr("Remote ID failure");
    default:
      return null;
  }
}

/** Where the operator is, or took off from: from here, else from the drone. */
function operatorOf(d: Drone, home: Point | null): string | null {
  if (d.operator_lat == null || d.operator_lon == null) return null;
  const at = { lat: d.operator_lat, lon: d.operator_lon };
  const drone = d.lat !== null && d.lon !== null ? { lat: d.lat, lon: d.lon } : null;
  const o = home ? offset(home, at) : drone && offset(drone, at);
  if (!o) return null;
  const from = { distance: formatDistance(o.m), direction: compass(o.deg) };
  const place = home ? tr("{distance} {direction} of you", from) : tr("{distance} {direction} of the drone", from);
  return d.operator_place === "takeoff" ? tr("take-off point: {place}", { place }) : tr("operator: {place}", { place });
}

/** `home`: where the receiver is, when it is known. */
export function droneFacts(d: Drone, home: Point | null): string[] {
  const height = d.height_m === null ? null : num(d.height_m);
  const flying = d.speed_ms !== null && d.heading_deg !== null && d.speed_ms >= 0.5;
  const o = home && d.lat !== null && d.lon !== null ? offset(home, { lat: d.lat, lon: d.lon }) : null;
  return [
    kindOf(d.kind),
    statusOf(d),
    height !== null
      ? d.height_over === "ground"
        ? tr("{height} m above the ground", { height })
        : tr("{height} m above take-off", { height })
      : d.altitude_m !== null && tr("altitude {alt} m", { alt: num(d.altitude_m) }),
    flying && tr("heading {direction} at {speed} km/h", { direction: compass(d.heading_deg!), speed: num(d.speed_ms! * 3.6) }),
    o && tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }),
    operatorOf(d, home),
    d.operator_id && tr("operator's registration {id}", { id: d.operator_id }),
    d.note && quoted(d.note),
  ].filter((s): s is string => !!s);
}

/** Every drone once, as last heard: one may call over Bluetooth and Wi-Fi at the same time. */
export function dronesOf(entries: Entry[]): HeardDrone[] {
  const by = new Map<string, HeardDrone>();
  const add = (drone: Drone | null | undefined, address: string, at: number, entry: Entry) => {
    if (!drone) return;
    const key = drone.id ?? address;
    const had = by.get(key);
    if (!had || at > had.at) by.set(key, { key, drone, at, entry });
  };
  for (const e of entries) {
    for (const n of e.identity?.wifi?.networks ?? []) add(n.drone, n.bssid, n.last, e);
    for (const d of e.identity?.ble?.devices ?? []) add(d.drone, d.address, e.identity!.ble!.at, e);
  }
  return [...by.values()].sort((a, b) => b.at - a.at);
}
