// Where the user is, as far as the radio goes: which APRS channel, which VDL2 channels, how TV channels are
// numbered, which short-range bands sensors use and which band plan gives hints. Recognition itself never
// depends on this (it goes by what a signal shows); only defaults, names and hints do.
//
// The region is the user's choice in the settings or, by default, a guess: the country the mobile networks on
// the air announce (MCC from GSM, LTE or TETRA cells), else the browser's time zone.
import { regionOfMcc } from "./countries.ts";
import { msg } from "./i18n.ts";

export type RegionId =
  | "europe"
  | "north_america"
  | "latin_america"
  | "brazil"
  | "japan"
  | "china"
  | "taiwan"
  | "korea"
  | "australia"
  | "new_zealand"
  | "asia";

export type TvRaster = "cept" | "atsc" | "japan" | "australia" | "china";
export type PlanId = "cept" | "fcc" | "world";

export type Region = {
  id: RegionId;
  /** English; tr() where shown. */
  label: string;
  /** The national APRS channel (1200 bd AFSK), Hz. */
  aprsHz: number;
  /** VDL2 channels to decode, Hz; 136.975 MHz is the common signalling channel everywhere. */
  vdl2: number[];
  tv: TvRaster;
  /** Top of terrestrial TV in UHF, Hz: above it the band went to mobile networks. */
  tvTopHz: number;
  /** Where rtl_433 is worth a long listen, most likely first, Hz. */
  ism: number[];
  /** A monitor frequency whose 4 MHz cover the region's main LoRa channels: LoRaWAN's default ones and
   *  Meshtastic's public channel, Hz. */
  lora: number;
  /** FANET's channels, Hz, as its reference firmware (fanet-stm32) gives them by zone: 868.2 MHz at 250 kHz by
   *  default, 920.8 MHz at 500 kHz in the Americas and Oceania, 923.2 MHz at 125 kHz in East Asia, 866.2 MHz in India.
   *  Israel's 918.5 MHz is left out of Europe's. */
  fanet: number[];
  /** A strong steady carrier that is on around the clock and out of the ground wave's reach for most: meteors give its
   *  echoes. In Europe the French space surveillance radar GRAVES, near Dijon. The television carriers that served for
   *  this elsewhere are off the air. */
  echoes?: { hz: number; from: string };
  plan: PlanId;
};

const VDL2_EUROPE = [136.725e6, 136.775e6, 136.825e6, 136.875e6, 136.975e6];
const VDL2_NORTH_AMERICA = [136.65e6, 136.7e6, 136.8e6, 136.975e6];
/** Where the local channels are not known: every channel in use somewhere. */
const VDL2_ANY = [...new Set([...VDL2_NORTH_AMERICA, ...VDL2_EUROPE])].sort((a, b) => a - b);

export const REGIONS: Region[] = [
  { id: "europe", label: msg("Europe, Africa, Middle East"), aprsHz: 144.8e6, vdl2: VDL2_EUROPE, tv: "cept", tvTopHz: 694e6, ism: [433.92e6, 868.3e6], lora: 868.3e6, fanet: [868.2e6], echoes: { hz: 143.05e6, from: "GRAVES" }, plan: "cept" },
  { id: "north_america", label: msg("USA, Canada, Mexico"), aprsHz: 144.39e6, vdl2: VDL2_NORTH_AMERICA, tv: "atsc", tvTopHz: 608e6, ism: [315e6, 915e6, 433.92e6], lora: 905.5e6, fanet: [920.8e6], plan: "fcc" },
  { id: "latin_america", label: msg("Latin America"), aprsHz: 144.39e6, vdl2: VDL2_ANY, tv: "atsc", tvTopHz: 698e6, ism: [433.92e6, 915e6, 315e6], lora: 905.5e6, fanet: [920.8e6], plan: "world" },
  { id: "brazil", label: msg("Brazil"), aprsHz: 145.57e6, vdl2: VDL2_ANY, tv: "atsc", tvTopHz: 698e6, ism: [433.92e6, 915e6], lora: 917.5e6, fanet: [920.8e6], plan: "world" },
  { id: "japan", label: msg("Japan"), aprsHz: 144.66e6, vdl2: VDL2_ANY, tv: "japan", tvTopHz: 710e6, ism: [315e6, 920.6e6, 426e6], lora: 922.4e6, fanet: [923.2e6], plan: "world" },
  { id: "china", label: msg("China"), aprsHz: 144.64e6, vdl2: VDL2_ANY, tv: "china", tvTopHz: 698e6, ism: [433.92e6, 315e6], lora: 471.5e6, fanet: [920.8e6, 923.2e6], plan: "world" },
  { id: "taiwan", label: msg("Taiwan"), aprsHz: 144.64e6, vdl2: VDL2_ANY, tv: "atsc", tvTopHz: 698e6, ism: [433.92e6, 915e6], lora: 923.0e6, fanet: [923.2e6], plan: "world" },
  { id: "korea", label: msg("South Korea"), aprsHz: 144.39e6, vdl2: VDL2_ANY, tv: "atsc", tvTopHz: 698e6, ism: [433.92e6, 920e6], lora: 922.4e6, fanet: [923.2e6], plan: "world" },
  { id: "australia", label: msg("Australia"), aprsHz: 145.175e6, vdl2: VDL2_ANY, tv: "australia", tvTopHz: 694e6, ism: [433.92e6, 915e6], lora: 917.5e6, fanet: [920.8e6], plan: "world" },
  { id: "new_zealand", label: msg("New Zealand"), aprsHz: 144.575e6, vdl2: VDL2_ANY, tv: "cept", tvTopHz: 694e6, ism: [433.92e6, 921e6], lora: 917.5e6, fanet: [920.8e6], plan: "world" },
  { id: "asia", label: msg("Rest of Asia and Oceania"), aprsHz: 144.39e6, vdl2: VDL2_ANY, tv: "cept", tvTopHz: 694e6, ism: [433.92e6, 868.3e6, 915e6], lora: 923.0e6, fanet: [866.2e6, 868.2e6], plan: "world" },
];

/** APRS channels in use somewhere, for the user to pick another one (a border, a trip, a local custom). */
export const APRS_CHANNELS = [144.39e6, 144.575e6, 144.64e6, 144.66e6, 144.8e6, 144.93e6, 145.175e6, 145.57e6];

/** Countries whose APRS channel differs from their region's (by MCC). */
const APRS_BY_COUNTRY: Record<number, number> = { 714: 144.93e6, 748: 144.93e6 };

export function regionById(id: RegionId): Region {
  return REGIONS.find((r) => r.id === id) ?? REGIONS[0];
}

// ---------- the active region (the store sets it; names, rasters and plans read it) ----------

let active: Region = REGIONS[0];
let activeCountry: number | null = null;

export function setActiveRegion(id: RegionId, country: number | null) {
  active = regionById(id);
  activeCountry = country;
}

export function region(): Region {
  return active;
}

/** De-emphasis of FM broadcasting, us: 75 in the Americas and South Korea, 50 elsewhere (ITU-R BS.450). */
export function deemphasisUs(): number {
  return (["north_america", "latin_america", "brazil", "korea"] as RegionId[]).includes(active.id) ? 75 : 50;
}

const APRS_KEY = "sdretriever.aprsHz";

/** The APRS channel of the user's region and country. */
export function regionAprsHz(): number {
  return (activeCountry !== null ? APRS_BY_COUNTRY[activeCountry] : undefined) ?? active.aprsHz;
}

/** The APRS channel to listen on: the one the user picked, else the region's. */
export function aprsHz(): number {
  const own = typeof localStorage !== "undefined" ? Number(localStorage.getItem(APRS_KEY)) : NaN;
  return APRS_CHANNELS.includes(own) ? own : regionAprsHz();
}

/** Another APRS channel than the region's (null: back to the region's). */
export function setAprsHz(hz: number | null) {
  if (hz === null || hz === regionAprsHz()) localStorage.removeItem(APRS_KEY);
  else localStorage.setItem(APRS_KEY, String(hz));
}

// ---------- guessing ----------

export type RegionGuess = { id: RegionId; country: number | null; source: "network" | "timezone" | "default" };

/** The country most of the decoded cells belong to, when there is one. */
export function guessFromNetworks(mccs: number[]): RegionGuess | null {
  const n = new Map<number, number>();
  for (const m of mccs) if (m !== 901 && m !== 1 && m !== 999) n.set(m, (n.get(m) ?? 0) + 1);
  const top = [...n].sort((a, b) => b[1] - a[1])[0];
  if (!top) return null;
  const id = regionOfMcc(top[0]);
  return id ? { id, country: top[0], source: "network" } : null;
}

/** Time zones that name a country whose radio differs from its continent's (MCC for the country). */
const ZONES: Record<string, [RegionId, number | null]> = {
  "Asia/Tokyo": ["japan", 440],
  "Asia/Shanghai": ["china", 460],
  "Asia/Urumqi": ["china", 460],
  "Asia/Hong_Kong": ["china", 454],
  "Asia/Macau": ["china", 455],
  "Asia/Taipei": ["taiwan", 466],
  "Asia/Seoul": ["korea", 450],
  "Pacific/Auckland": ["new_zealand", 530],
  "Pacific/Chatham": ["new_zealand", 530],
  "America/Montevideo": ["latin_america", 748],
  "America/Panama": ["latin_america", 714],
  "Atlantic/Bermuda": ["north_america", 350],
  "America/Puerto_Rico": ["north_america", 330],
};

/** Latin American zones (Mexico and the Caribbean count with North America: same channels and TV raster). */
const LATIN = /^America\/(Argentina\/|Bogota|Lima|Santiago|Caracas|La_Paz|Asuncion|Guayaquil|Guatemala|Costa_Rica|El_Salvador|Tegucigalpa|Managua|Belize|Cayenne|Paramaribo|Guyana|Punta_Arenas)/;
const BRAZIL = /^America\/(Sao_Paulo|Bahia|Fortaleza|Recife|Maceio|Belem|Manaus|Cuiaba|Campo_Grande|Porto_Velho|Boa_Vista|Rio_Branco|Araguaina|Santarem|Noronha|Eirunepe)$/;
/** Asian zones in ITU Region 1: the Middle East, Russia east of the Urals, the Caucasus and Central Asia. */
const ASIA_IN_REGION_1 = /^Asia\/(Jerusalem|Tel_Aviv|Gaza|Hebron|Beirut|Damascus|Amman|Baghdad|Kuwait|Riyadh|Qatar|Bahrain|Dubai|Muscat|Aden|Tehran|Baku|Tbilisi|Yerevan|Nicosia|Famagusta|Almaty|Qostanay|Aqtobe|Aqtau|Atyrau|Oral|Qyzylorda|Tashkent|Samarkand|Dushanbe|Bishkek|Ashgabat|Yekaterinburg|Omsk|Novosibirsk|Barnaul|Tomsk|Novokuznetsk|Krasnoyarsk|Irkutsk|Chita|Yakutsk|Khandyga|Vladivostok|Ust-Nera|Magadan|Sakhalin|Srednekolymsk|Kamchatka|Anadyr)$/;

export function guessFromTimeZone(zone: string | undefined): RegionGuess {
  if (!zone) return { id: "europe", country: null, source: "default" };
  const z = ZONES[zone];
  if (z) return { id: z[0], country: z[1], source: "timezone" };
  const pick = (id: RegionId): RegionGuess => ({ id, country: null, source: "timezone" });
  if (BRAZIL.test(zone)) return { id: "brazil", country: 724, source: "timezone" };
  if (LATIN.test(zone)) return pick("latin_america");
  if (zone.startsWith("America/")) return pick("north_america");
  if (zone.startsWith("Australia/")) return { id: "australia", country: 505, source: "timezone" };
  if (zone.startsWith("Europe/") || zone.startsWith("Africa/") || ASIA_IN_REGION_1.test(zone)) return pick("europe");
  if (/^Atlantic\/(Reykjavik|Canary|Azores|Madeira|Faroe|Cape_Verde|St_Helena)$/.test(zone)) return pick("europe");
  if (zone.startsWith("Asia/") || zone.startsWith("Indian/") || zone.startsWith("Pacific/")) return pick("asia");
  return { id: "europe", country: null, source: "default" };
}

// ---------- TV channels ----------

type TvChannel = { name: string; centreHz: number; widthHz: number };

/** The channels of a raster: name, centre and width. */
function rasterChannels(r: TvRaster): TvChannel[] {
  const out: TvChannel[] = [];
  const add = (name: string | number, centreMhz: number, widthMhz: number) =>
    out.push({ name: String(name), centreHz: Math.round(centreMhz * 1e6), widthHz: widthMhz * 1e6 });
  switch (r) {
    case "cept":
      for (let n = 5; n <= 12; n++) add(n, 177.5 + 7 * (n - 5), 7); // VHF Band III
      for (let n = 21; n <= 69; n++) add(n, 306 + 8 * n, 8);
      break;
    case "atsc": // North America, Korea, Taiwan; ISDB-Tb in Latin America numbers its 6 MHz channels the same way
      [57, 63, 69, 79, 85].forEach((c, i) => add(i + 2, c, 6));
      for (let n = 7; n <= 13; n++) add(n, 135 + 6 * n, 6);
      for (let n = 14; n <= 69; n++) add(n, 389 + 6 * n, 6);
      break;
    case "japan": // ISDB-T: the OFDM block sits 1/7 MHz above the channel centre
      for (let n = 13; n <= 62; n++) add(n, 473 + 6 * (n - 13) + 1 / 7, 6);
      break;
    case "australia": // 7 MHz, with channel 9A between 9 and 10
      for (let n = 6; n <= 9; n++) add(n, 177.5 + 7 * (n - 6), 7);
      add("9A", 205.5, 7);
      for (let n = 10; n <= 12; n++) add(n, 212.5 + 7 * (n - 10), 7);
      for (let n = 28; n <= 51; n++) add(n, 333.5 + 7 * n, 7);
      break;
    case "china": // DTMB, 8 MHz, with a gap between DS-24 and DS-25
      for (let n = 13; n <= 24; n++) add(n, 474 + 8 * (n - 13), 8);
      for (let n = 25; n <= 57; n++) add(n, 610 + 8 * (n - 25), 8);
      break;
  }
  return out;
}

const rasters = new Map<TvRaster, TvChannel[]>();

/** The TV channel holding `hz` in the active region's raster. */
export function tvChannelAt(hz: number): TvChannel | null {
  let list = rasters.get(active.tv);
  if (!list) rasters.set(active.tv, (list = rasterChannels(active.tv)));
  return list.find((c) => Math.abs(hz - c.centreHz) <= c.widthHz / 2) ?? null;
}

/** A TV channel's elementary rate over its width: DVB-T's, and what every TV decoder takes. */
export const TV_RATE_PER_HZ = 8 / 7;

/** The TV channel that a recording from `minHz` to `maxHz` holds by itself, as one made at a channel's elementary rate
 *  does. It may come from anywhere, so the active region's raster says nothing about it. */
export function tvChannelRecorded(minHz: number, maxHz: number): { centreHz: number; widthHz: number } | null {
  const widthHz = [6e6, 7e6, 8e6].find((w) => Math.abs(maxHz - minHz - w * TV_RATE_PER_HZ) < 10);
  return widthHz === undefined ? null : { centreHz: Math.round((minHz + maxHz) / 2), widthHz };
}
