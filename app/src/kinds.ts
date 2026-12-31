// The kinds of signals that a decoder reads, under one name each, whether recognition read one in a capture or a session as
// it went: the classes of dsp/src/classify.rs, and a few that only sessions read.
import { isAuracast } from "./auracast.ts";
import { isBtc } from "./btc.ts";
import { isDrone } from "./drones.ts";
import { classLabel } from "./classes.ts";
import { confirmedAt } from "./confirmed.ts";
import { FANET, isAdsl } from "./gliders.ts";
import { tr } from "./i18n.ts";
import { isLora } from "./lora.ts";
import { isMeter } from "./meters.ts";
import { PULSES } from "./pulses.ts";
import type { FromRadio, Identified, IsmEvent } from "./radio/protocol.ts";
import { isElrs } from "./elrs.ts";
import { isSigfox } from "./sigfox.ts";
import { isWpan } from "./zigbee.ts";
import { isZwave } from "./zwave.ts";

/** What only sessions read, by the names their pages have. */
const LABELS: Record<string, string> = {
  aprs: "APRS",
  navtex: "NAVTEX",
  safetynet: "SafetyNET",
  aero: "Inmarsat Aero",
  get fax() { return tr("Weather charts"); },
  ft8: "FT8",
  ft4: "FT4",
  js8: "JS8",
  wspr: "WSPR",
  fanet: "FANET",
  get timecode() { return tr("Time signals"); },
};

export const kindLabel = (kind: string): string => LABELS[kind] ?? classLabel({ class: kind, confidence: 1, family: "unknown", evidence: [] });

/** What carries words to one person, or talk that others are not part of. Whoever wants the samples of these records them. */
const PERSONAL = new Set(["pocsag", "flex", "fm_voice", "ssb_voice", "dmr", "tetra", "p25", "nxdn", "dpmr", "mpt1327", "tetrapol", "dect"]);

export const personal = (kind: string): boolean => PERSONAL.has(kind);

/** The kind that a decoder read in a capture; null when it only looks like one. */
export function kindIn(r: Pick<Identified, "classification" | "ism">): string | null {
  const devices = (r.ism ?? []).map((message) => ({ message }));
  return confirmedAt({ ...r.classification, at: 1, ism: { devices } }) === null ? null : r.classification.class;
}

/** All that decoders read in a capture: the signal, and the devices heard beside it. */
export function kindsIn(r: Pick<Identified, "classification" | "ism">): string[] {
  return [...new Set([kindIn(r), ...(r.ism ?? []).map(deviceKind)].filter((k) => k !== null))];
}

function deviceKind(ev: IsmEvent): string | null {
  if (ev.model === PULSES) return null;
  if (ev.model === FANET) return "fanet";
  if (isLora(ev)) return "lora";
  if (isMeter(ev)) return "wmbus";
  if (isWpan(ev)) return "wpan";
  if (isZwave(ev)) return "zwave";
  if (isSigfox(ev)) return "sigfox";
  if (isElrs(ev)) return "elrs";
  if (isBtc(ev)) return "btc";
  if (isAuracast(ev) || isDrone(ev)) return "ble";
  return isAdsl(ev) ? "adsl" : "ism_device";
}

/** The kinds that a session has read, by one of its reports. */
export function kindsHeard(m: FromRadio): string[] {
  const one = (heard: boolean, kind: string) => (heard ? [kind] : []);
  switch (m.type) {
    case "aircraft":
      return one(m.aircraft.length > 0, "adsb");
    case "ismEvents":
      return [...new Set(m.events.map(deviceKind).filter((k) => k !== null))];
    case "aprs":
      return one(m.packets > 0, "aprs");
    case "dmr":
      return [...one(m.summary.calls.length > 0, "dmr"), ...new Set(m.voice.calls.map((c) => c.mode.toLowerCase().replace("-", "")))];
    case "sondes":
      return one(m.sondes.length > 0, "radiosonde");
    case "vdl2":
      return one(m.summary.stations.length > 0, "vdl2");
    case "acars":
      return one(m.summary.count > 0, "acars");
    case "hfdl":
      return one(m.summary.bursts > 0, "hfdl");
    case "aero":
      return one(m.summary.on_air.some((c) => c.frames > 0), "aero");
    case "timeHeard":
      return ["timecode"];
    case "timecode":
      return one(m.summary.stations.length > 0, "timecode");
    case "navtex":
      return one(m.summary.messages.some((x) => x.whole), "navtex");
    case "safetynet":
      return one(m.summary.messages.some((x) => x.whole), "safetynet");
    case "fax":
      return one(m.summary.pictures.some((p) => p.lines > 100), "fax");
    case "hams":
      return [...new Set(m.summary.stations.map((s) => s.mode))];
    case "dsc":
      return one(m.summary.calls.length > 0, "dsc");
    case "sarsat":
      return one(m.summary.bursts > 0, "sarsat");
    case "sstv":
      return one(m.summary.pictures.length > 0, "sstv");
    case "ais":
      return one(m.summary.messages > 0, "ais");
    case "meteorPass":
      return one(m.summary.frames > 0, "meteor_lrpt");
    case "geosat":
      return one(m.summary.frames > 0, "geosat");
    case "listenRds":
      return one(!!m.station?.ps.trim(), "fm_broadcast");
    case "dabStatus":
      return one(!!m.status.ensemble, "dab");
    case "drmStatus":
      return one(m.status.audio.ok > 0, "drm");
    default:
      return [];
  }
}
