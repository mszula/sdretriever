// Screens: one per group of services, each with the bands to sweep when the user wants only that group. A signal
// lands on a screen by what recognition says it is; the bands only steer the sweep (the user's choice), so they
// span what the services use in every region.
import { Binary, CircleHelp, Mic, Plane, Radio, RadioTower, Tv, Wifi, type LucideIcon } from "lucide-react";

import { msg } from "./i18n.ts";
import { tvChannelAt } from "./region.ts";
import { shownFreq, type Entry } from "./signals.ts";

export type ScreenId = "radio" | "tv" | "cellular" | "wireless" | "aviation" | "voice" | "devices" | "unknown";

export type Screen = {
  id: ScreenId;
  /** English; tr() where shown. */
  label: string;
  icon: LucideIcon;
  /** One sentence on what is there (English; tr() where shown). */
  about: string;
  /** Bands to sweep for this screen, MHz; null: the whole range. */
  bands: [number, number][] | null;
};

export const SCREENS: Screen[] = [
  {
    id: "radio",
    label: msg("Radio"),
    icon: Radio,
    about: msg("FM stations and DAB+ ensembles in range."),
    bands: [
      [64, 110],
      [174, 240],
    ],
  },
  {
    id: "tv",
    label: msg("TV"),
    icon: Tv,
    about: msg("Terrestrial TV multiplexes with their channel numbers."),
    bands: [
      [174, 230],
      [470, 862],
    ],
  },
  {
    id: "cellular",
    label: msg("Cellular"),
    icon: RadioTower,
    about: msg("GSM and LTE base stations with operator and cell number."),
    bands: [
      [700, 960],
      [1427, 1518],
      [1710, 2200],
      [2300, 2700],
      [3300, 3800],
    ],
  },
  {
    id: "wireless",
    label: msg("Wi-Fi and Bluetooth"),
    icon: Wifi,
    about: msg("Wi-Fi networks and Bluetooth devices nearby."),
    bands: [
      [2400, 2500],
      [5150, 5900],
      [5925, 6000],
    ],
  },
  {
    id: "aviation",
    label: msg("Aviation"),
    icon: Plane,
    about: msg("Aircraft, air traffic radio and navigation beacons."),
    bands: [
      [108, 137],
      [1080, 1100],
    ],
  },
  {
    id: "voice",
    label: msg("Radio comms"),
    icon: Mic,
    about: msg("Radio amateurs, emergency services, businesses and cordless phones."),
    bands: [
      [26, 28],
      [136, 175],
      [380, 470],
      [1880, 1930],
    ],
  },
  {
    id: "devices",
    label: msg("Devices"),
    icon: Binary,
    about: msg("Weather sensors, remotes, meters and LoRa (Meshtastic, LoRaWAN) on 315, 433, 868 and 915 MHz."),
    bands: [
      [169, 170],
      [314, 316],
      [433, 435],
      [863, 870],
      [902, 928],
    ],
  },
  {
    id: "unknown",
    label: msg("Unknown"),
    icon: CircleHelp,
    about: msg("Signals not checked yet, and ones that match nothing known."),
    bands: null,
  },
];

/** The groups that have a page of their own (unknown signals live on the spectrum page). */
export const NAV_SCREENS = SCREENS.filter((s) => s.id !== "unknown") as (Screen & { id: Exclude<ScreenId, "unknown"> })[];

/** The screen a signal belongs to. Airband AM voice goes with aviation (108–137 MHz is aeronautical everywhere). */
export function screenOf(e: Entry): ScreenId {
  const c = e.identity?.class;
  const mhz = shownFreq(e) / 1e6;
  if (c === "adsb" || (c === "am_voice" && mhz >= 108 && mhz <= 137)) return "aviation";
  if (c === "ble") return "wireless";
  switch (e.family) {
    case "broadcast":
      return "radio";
    case "tv":
      return "tv";
    case "cellular":
      return "cellular";
    case "wifi":
      return "wireless";
    case "aviation":
      return "aviation";
    case "voice":
      return "voice";
    case "data":
      return "devices";
    default:
      return "unknown";
  }
}

/** The TV channel of a multiplex centre in the region's numbering ("33", "9A"), when it sits near a channel's
 *  centre. */
export function tvChannel(hz: number): string | null {
  const c = tvChannelAt(hz);
  return c && Math.abs(c.centreHz - hz) < 1.5e6 ? c.name : null;
}

/** Centre of the TV channel holding `hz` in the region's raster, Hz. */
export function tvChannelCentre(hz: number): number | null {
  return tvChannelAt(hz)?.centreHz ?? null;
}

/** DAB block (5A…13F) of an ensemble centre in Band III. */
const DAB_BLOCKS: [string, number][] = [
  ["5A", 174.928], ["5B", 176.64], ["5C", 178.352], ["5D", 180.064], ["6A", 181.936], ["6B", 183.648], ["6C", 185.36],
  ["6D", 187.072], ["7A", 188.928], ["7B", 190.64], ["7C", 192.352], ["7D", 194.064], ["8A", 195.936], ["8B", 197.648],
  ["8C", 199.36], ["8D", 201.072], ["9A", 202.928], ["9B", 204.64], ["9C", 206.352], ["9D", 208.064], ["10A", 209.936],
  ["10N", 210.096], ["10B", 211.648], ["10C", 213.36], ["10D", 215.072], ["11A", 216.928], ["11N", 217.088],
  ["11B", 218.64], ["11C", 220.352], ["11D", 222.064], ["12A", 223.936], ["12N", 224.096], ["12B", 225.648],
  ["12C", 227.36], ["12D", 229.072], ["13A", 230.784], ["13B", 232.496], ["13C", 234.208], ["13D", 235.776],
  ["13E", 237.488], ["13F", 239.2],
];

/** Centre of the DAB block nearest `hz`, Hz, when within 0.8 MHz of it (Band III only). */
export function dabBlockCentre(hz: number): number | null {
  const mhz = hz / 1e6;
  let best: number | null = null;
  for (const [, c] of DAB_BLOCKS) if (best === null || Math.abs(c - mhz) < Math.abs(best - mhz)) best = c;
  return best !== null && Math.abs(best - mhz) <= 0.8 ? best * 1e6 : null;
}

export function dabBlock(hz: number): string | null {
  const mhz = hz / 1e6;
  let best: [string, number] | null = null;
  for (const b of DAB_BLOCKS) if (!best || Math.abs(b[1] - mhz) < Math.abs(best[1] - mhz)) best = b;
  return best && Math.abs(best[1] - mhz) < 0.6 ? best[0] : null;
}

/** Wi-Fi channel number of a centre frequency (2.4 and 5 GHz). */
export function wifiChannel(hz: number): number | null {
  const mhz = hz / 1e6;
  if (mhz >= 2400 && mhz <= 2500) {
    const ch = Math.round((mhz - 2407) / 5);
    return ch >= 1 && ch <= 14 ? ch : null;
  }
  if (mhz >= 5150 && mhz <= 5900) return Math.round((mhz - 5000) / 5);
  return null;
}
