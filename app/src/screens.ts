// Screens: one per group of services, each with the bands to sweep when the user wants only that group. A signal
// lands on a screen by what recognition says it is; the bands only steer the sweep (the user's choice), so they
// span what the services use in every region.
import { Binary, CircleHelp, Mic, Plane, Radio, RadioTower, Tv, Wifi, type LucideIcon } from "lucide-react";

import { shownFreq, type Entry } from "./signals.ts";

export type ScreenId = "radio" | "tv" | "cellular" | "wireless" | "aviation" | "voice" | "devices" | "unknown";

export type Screen = {
  id: ScreenId;
  label: string;
  icon: LucideIcon;
  /** One sentence on what is there. */
  about: string;
  /** Bands to sweep for this screen, MHz; null: the whole range. */
  bands: [number, number][] | null;
};

export const SCREENS: Screen[] = [
  {
    id: "radio",
    label: "Radio",
    icon: Radio,
    about: "Stacje FM z nazwą i tekstem z RDS, multipleksy DAB+. Kliknij stację, żeby słuchać.",
    bands: [
      [64, 110],
      [174, 240],
    ],
  },
  {
    id: "tv",
    label: "Telewizja",
    icon: Tv,
    about: "Multipleksy telewizji naziemnej (DVB-T i DVB-T2) z numerem kanału.",
    bands: [
      [174, 230],
      [470, 862],
    ],
  },
  {
    id: "cellular",
    label: "Komórki",
    icon: RadioTower,
    about: "Stacje bazowe GSM i LTE z siecią, obszarem (LAC, TAC) i numerem komórki (dla LTE także eNodeB, szerokość i liczba anten) oraz nośne 5G z pasmem i EARFCN.",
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
    label: "Wi-Fi i Bluetooth",
    icon: Wifi,
    about: "Kanały Wi-Fi i ogłoszenia Bluetooth LE z urządzeniami w pobliżu.",
    bands: [
      [2400, 2500],
      [5150, 5900],
      [5925, 6000],
    ],
  },
  {
    id: "aviation",
    label: "Lotnictwo",
    icon: Plane,
    about: "Samoloty z ADS-B na mapie i kanały głosowe pasma lotniczego (AM).",
    bands: [
      [108, 137],
      [1080, 1100],
    ],
  },
  {
    id: "voice",
    label: "Łączność",
    icon: Mic,
    about: "Sieci TETRA, bazy telefonów DECT i łączność głosowa (AM, FM).",
    bands: [
      [26, 28],
      [136, 175],
      [380, 470],
      [1880, 1930],
    ],
  },
  {
    id: "devices",
    label: "Urządzenia",
    icon: Binary,
    about: "Czujniki pogody, piloty i liczniki z 433/868 MHz (rtl_433) oraz inne paczki danych.",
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
    label: "Nierozpoznane",
    icon: CircleHelp,
    about: "Sygnały jeszcze niesprawdzone albo takie, których cechy nie pasują do niczego znanego.",
    bands: null,
  },
];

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

/** European UHF/VHF TV channel of a multiplex centre, when it sits on the raster. */
export function tvChannel(hz: number): number | null {
  const mhz = hz / 1e6;
  if (mhz >= 470 && mhz <= 862) {
    const ch = Math.round((mhz - 306) / 8);
    return Math.abs(306 + ch * 8 - mhz) < 1.5 ? ch : null;
  }
  if (mhz >= 174 && mhz <= 230) {
    const ch = Math.round((mhz - 177.5) / 7) + 5;
    return Math.abs(177.5 + (ch - 5) * 7 - mhz) < 1.5 ? ch : null;
  }
  return null;
}

/** Centre of the TV channel holding `hz` (UHF 21–69, 8 MHz; VHF 5–12, 7 MHz), Hz. */
export function tvChannelCentre(hz: number): number | null {
  const mhz = hz / 1e6;
  if (mhz >= 470 && mhz <= 862) return (306 + 8 * Math.round((mhz - 306) / 8)) * 1e6;
  if (mhz >= 174 && mhz <= 230) return (177.5 + 7 * (Math.round((mhz - 177.5) / 7))) * 1e6;
  return null;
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
