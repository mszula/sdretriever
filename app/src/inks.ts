// The seven inks: which family of signals prints in which colour, the same on the dial, in lists, on the keys of
// the pages and on maps. A signal gets its ink once it is recognised; what is unknown, a bare carrier or not
// checked yet stays in plain ink. The colours themselves are in styles/tokens.css.
import type { Category } from "./bands.ts";
import type { Family } from "./classes.ts";
import type { ScreenId } from "./screens.ts";

export type Ink = "radio" | "air" | "voice" | "tv" | "cell" | "data" | "wifi";

/** Left to right, as on the retriever's stick. */
export const INKS: Ink[] = ["radio", "air", "voice", "tv", "cell", "data", "wifi"];

const FAMILY_INK: Partial<Record<Family, Ink>> = {
  broadcast: "radio",
  tv: "tv",
  cellular: "cell",
  wifi: "wifi",
  aviation: "air",
  voice: "voice",
  data: "data",
};

const SCREEN_INK: Record<ScreenId, Ink | undefined> = {
  radio: "radio",
  tv: "tv",
  cellular: "cell",
  wireless: "wifi",
  aviation: "air",
  voice: "voice",
  devices: "data",
  unknown: undefined,
};

/** The band plan's categories; what no page covers (satellites) has no ink. */
const CATEGORY_INK: Partial<Record<Category, Ink>> = {
  broadcast: "radio",
  tv: "tv",
  cellular: "cell",
  aviation: "air",
  radar: "air",
  iot: "data",
  services: "voice",
  amateur: "voice",
  wifi: "wifi",
};

export const inkOfScreen = (id: ScreenId): Ink | undefined => SCREEN_INK[id];
export const inkOfCategory = (c: Category): Ink | undefined => CATEGORY_INK[c];

/** The ink of a recognised signal. AM voice in the airband counts as aviation, as on the pages (screenOf). */
export function inkOf(family: Family, cls?: string, mhz?: number): Ink | undefined {
  if (cls === "adsb" || (cls === "am_voice" && mhz !== undefined && mhz >= 108 && mhz <= 137)) return "air";
  if (cls === "ble" || cls === "btc") return "wifi";
  return FAMILY_INK[family];
}

/** The signature (components/Signature.tsx) that shows how a recognised signal looks on a waterfall. */
export type SignatureKind =
  | "fm" | "dab" | "tv" | "lte" | "gsm" | "wifi" | "ble" | "adsb" | "vor" | "ils" | "am" | "vdl2" | "sonde" | "tetra"
  | "dmr" | "dect" | "lora" | "sensor" | "cw" | "carrier" | "unknown";

const CLASS_SIGNATURE: Record<string, SignatureKind> = {
  fm_broadcast: "fm",
  fm_broadcast_mono: "fm",
  fm_wide: "fm",
  ofdm_lte_nr: "lte",
  lte: "lte",
  nr: "lte",
  nbiot: "lte",
  umts: "lte",
  gsm: "gsm",
  ble: "ble",
  btc: "ble",
  adsb: "adsb",
  adsl: "adsb",
  tetra: "tetra",
  mpt1327: "tetra",
  r09: "tetra",
  tetrapol: "tetra",
  dect: "dect",
  ism_device: "sensor",
  fsk_packets: "sensor",
  fsk_continuous: "sensor",
  psk_packets: "sensor",
  psk_continuous: "sensor",
  lora: "lora",
  wmbus: "sensor",
  wpan: "sensor",
  zwave: "sensor",
  sigfox: "sensor",
  elrs: "sensor",
  dmr: "dmr",
  dstar: "dmr",
  ysf: "dmr",
  p25: "dmr",
  nxdn: "dmr",
  dpmr: "dmr",
  m17: "dmr",
  radiosonde: "sonde",
  pocsag: "sensor",
  flex: "sensor",
  eot: "sensor",
  uat: "adsb",
  meteor_lrpt: "tetra",
  geosat: "tetra",
  orbcomm: "tetra",
  iridium: "tetra",
  gps: "tetra",
  beidou: "tetra",
  glonass: "tetra",
  radar_surveillance: "adsb",
  radar_marine: "adsb",
  radar_weather: "adsb",
  radar_oth: "adsb",
  ssr: "adsb",
  radar: "adsb",
  v2x: "wifi",
  fm_voice: "am",
  ssb_voice: "am",
  sstv: "am",
  dme: "vor",
  tacan: "vor",
  vdl2: "vdl2",
  acars: "vdl2",
  hfdl: "vdl2",
  ais: "vdl2",
  dsc: "vdl2",
  sarsat: "vdl2",
  argos: "sensor",
  homing: "am",
  drm: "dab",
  cdr: "dab",
  hd_radio: "dab",
  packet: "sensor",
  vor: "vor",
  ils_loc: "ils",
  ils_gs: "ils",
  marker: "ils",
  ndb: "vor",
  ofdm_wifi: "wifi",
  wifi: "wifi",
  wifi_beacons: "wifi",
  wifi_dsss: "wifi",
  ofdm_dab: "dab",
  dab: "dab",
  dvbt2: "tv",
  dvbt: "tv",
  isdbt: "tv",
  atsc: "tv",
  atsc3: "tv",
  dtmb: "tv",
  dvbs: "tv",
  dvbs2: "tv",
  ofdm_dvbt: "tv",
  analog_tv: "tv",
  fm_video: "fm",
  am: "am",
  am_voice: "am",
  am_broadcast: "am",
  carrier: "carrier",
  narrow_constant: "cw",
  narrow_constant_bursts: "cw",
  tdma_bursts: "dmr",
};

const SCREEN_SIGNATURE: Record<ScreenId, SignatureKind> = {
  radio: "fm",
  tv: "tv",
  cellular: "lte",
  wireless: "wifi",
  aviation: "adsb",
  voice: "am",
  devices: "lora",
  unknown: "unknown",
};

/** A class by its own signature, else by its family's. */
export function signatureOf(cls: string | undefined, family?: Family): SignatureKind {
  const own = cls ? CLASS_SIGNATURE[cls] : undefined;
  if (own) return own;
  const byFamily: Partial<Record<Family, SignatureKind>> = {
    broadcast: "fm", tv: "tv", cellular: "lte", wifi: "wifi", aviation: "adsb", voice: "am", data: "sensor", carrier: "carrier",
  };
  return (family && byFamily[family]) ?? "unknown";
}

export const signatureOfScreen = (id: ScreenId): SignatureKind => SCREEN_SIGNATURE[id];
