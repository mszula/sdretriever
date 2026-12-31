// What to call a signal: a word or two for the flags on the dial, and a line of facts for the lists.
import { formatFreq, formatWidth } from "./bands.ts";
import { categoryLabel } from "./ble.ts";
import { radioText, stationName } from "./bulletins.ts";
import { classLabel } from "./classes.ts";
import { ago, tr, trn } from "./i18n.ts";
import { geosatName } from "./geosat.ts";
import { inkOf, signatureOf, type Ink, type SignatureKind } from "./inks.ts";
import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { gsmName, operatorName } from "./plmn.ts";
import { eotFacts, pagerFacts, pagerName } from "./paging.ts";
import { station } from "./dsc.ts";
import { cdrName, programmeName } from "./cdr.ts";
import { drmName, serviceName } from "./drm.ts";
import { hdPrograms } from "./hdradio.ts";
import { dmeFacts, dmeName, fmVoiceFacts, videoFacts } from "./analogue.ts";
import { transportFacts } from "./r09.ts";
import { radarFacts, v2xFacts, v2xName } from "./radars.ts";
import { umtsCellName } from "./carriers.ts";
import { navaidName } from "./navaids.ts";
import type { BleReport } from "./radio/protocol.ts";
import { DEFAULT_RADIO, kindOfId, RADIOS } from "./radio/radios.ts";
import { dabBlock, tvChannel, tvChannelCentre } from "./screens.ts";
import { kindShort, shownFreq, shownWidth, type Entry } from "./signals.ts";
import { radioLabel, store, type Unchecked } from "./store.ts";
import { sondeName } from "./sonde.ts";
import { country } from "./tetra.ts";
import { tetrapolFacts } from "./tetrapol.ts";
import { programmesOf } from "./tv.ts";
import { mainNetwork, ssidLabel } from "./wifi.ts";

/** 104.500 MHz, 2.4370 GHz. */
export const freqText = (hz: number) => formatFreq(hz, hz >= 1e9 ? 4 : 3);

/** An operator without its code: "Demo" of "Demo (999-01)". */
export const brand = (mcc: string, mnc: string) => operatorName(mcc, mnc).replace(/ \(.*\)$/, "");

/** The channel a multiplex sits on, in the region's numbering. A satellite system's carrier keeps to no channels: it goes
 *  by its only programme, its network, or its system. */
export function tvName(e: Entry): string {
  const dvbs = e.identity?.dvbs;
  if (dvbs) {
    const named = programmesOf(dvbs.ts).filter((s) => s.name);
    return (named.length === 1 ? named[0].name : dvbs.ts?.network_name) || dvbs.system;
  }
  const mid = (e.s.freq_lo + e.s.freq_hi) / 2;
  const ch = tvChannel(tvChannelCentre(mid) ?? mid);
  return ch ? tr("Channel {n}", { n: ch }) : tr("Multiplex");
}

/** Where a programme comes from, beside its name. */
export const tvPlace = (e: Entry): string => (e.identity?.dvbs ? freqText(shownFreq(e)) : tvName(e));

/** The ink of an entry: only a recognised signal has one. */
export const entryInk = (e: Entry): Ink | undefined => (e.identity ? inkOf(e.family, e.identity.class, shownFreq(e) / 1e6) : undefined);
export const entrySignature = (e: Entry): SignatureKind => signatureOf(e.identity?.class, e.family);

/** For the dial: null while nothing says what the signal is. */
export function flagName(e: Entry): string | null {
  if (e.emitter?.label) return e.emitter.label;
  const i = e.identity;
  if (!i || e.family === "unknown" || e.family === "carrier") return null;
  const ps = stationName(e.rds);
  if (ps) return ps;
  if (i.hd?.name) return i.hd.name;
  if (i.dab?.ensemble) return i.dab.ensemble;
  if (e.family === "tv") return tvName(e);
  if (i.lte) {
    const p = i.lte.cell?.sib1?.plmns[0];
    return p ? `${brand(p.mcc, p.mnc)} LTE` : "LTE";
  }
  if (i.nr) {
    const p = i.nr.sib1?.plmns[0];
    return p ? `${brand(p.mcc, p.mnc)} 5G` : "5G";
  }
  if (i.umts) return i.umts.plmn ? `${brand(i.umts.plmn.mcc, i.umts.plmn.mnc)} 3G` : "3G";
  if (i.nbiot) {
    const p = i.nbiot.plmns[0];
    return p ? `${brand(p.mcc, p.mnc)} NB-IoT` : "NB-IoT";
  }
  if (i.gsm) return [i.gsm.mcc && i.gsm.mnc && brand(i.gsm.mcc, i.gsm.mnc), gsmName(shownFreq(e))].filter(Boolean).join(" ");
  if (i.wifi?.networks.length) {
    const n = mainNetwork(i.wifi.networks)!;
    return n.drone ? ssidLabel(n) : (n.ssid ?? tr("Wi-Fi"));
  }
  if (i.vor) return navaidName(i.vor);
  if (i.sonde) return sondeName(i.sonde);
  if (i.adsb?.aircraft.length) return trn(i.adsb.aircraft.length, "{n} aircraft", "{n} aircraft");
  if (i.uat?.aircraft.length) return trn(i.uat.aircraft.length, "{n} aircraft (UAT)", "{n} aircraft (UAT)");
  if (i.geosat) return geosatName(i.geosat);
  if (i.pager) return pagerName(i.pager);
  if (i.dme) return dmeName(i.dme);
  if (i.v2x) return v2xName(i.v2x);
  if (i.eot?.units.length === 1) return tr("End of train {unit}", { unit: i.eot.units[0].unit });
  if (i.drm) return drmName(i.drm) ?? "DRM";
  if (i.class === "cdr") return (i.cdr && cdrName(i.cdr)) ?? "CDR";
  if (i.class === "hd_radio") return "HD Radio";
  if (i.class === "fm_video") return tr("Analogue video");
  if (i.class === "btc") return "Bluetooth";
  if (i.ism?.devices.length) {
    const models = [...new Set(i.ism.devices.map((d) => ismModel(d.message)))];
    return models.length === 1 ? models[0] : trn(i.ism.devices.length, "{n} device", "{n} devices");
  }
  const plain: Record<string, string> = { ble: "Bluetooth", adsb: "ADS-B", dect: "DECT", tetra: "TETRA", mpt1327: "MPT 1327", r09: "R09", tetrapol: "TETRAPOL", dmr: "DMR", dstar: "D-STAR", ysf: "YSF", p25: "P25", nxdn: "NXDN", dpmr: "dPMR", m17: "M17", sstv: "SSTV", sarsat: "406 MHz", argos: "Argos", nbiot: "NB-IoT", adsl: "ADS-L", uat: "UAT", pocsag: "POCSAG", flex: "FLEX", eot: "EOT", meteor_lrpt: "Meteor", orbcomm: "Orbcomm", iridium: "Iridium", dme: "DME", tacan: "TACAN", vdl2: "VDL2", acars: "ACARS", hfdl: "HFDL", ais: "AIS", dsc: "DSC", packet: "Packet 9600", lora: "LoRa", wmbus: "Wireless M-Bus", wpan: "Zigbee", zwave: "Z-Wave", wifi_beacons: tr("Wi-Fi") };
  if (plain[i.class]) return plain[i.class];
  if (i.class === "ofdm_dab" || i.class === "dab") return ["DAB", dabBlock(shownFreq(e))].filter(Boolean).join(" ");
  // tuned to a fraction of a kilohertz
  if (i.class === "ssb_voice") return formatFreq(shownFreq(e), 4).replace(/ .*$/, "");
  if (i.class === "am_voice" || i.class === "am_broadcast" || i.class === "fm_voice" || i.class.startsWith("fm_broadcast")) return formatFreq(shownFreq(e), 1).replace(/ .*$/, "");
  return classLabel(i, e.rds);
}

/** The full name of an entry, or null when nobody recognised or named it. The dial's name where it says as much. */
export function entryName(e: Entry): string | null {
  const i = e.identity;
  if (e.comb) return tr("Power supply interference");
  if (e.emitter?.label || stationName(e.rds) || (i && (i.gsm || i.vor || i.geosat?.satellite || i.hd?.name || i.dab?.ensemble || (i.drm && drmName(i.drm)) || (i.class === "cdr" && i.cdr && cdrName(i.cdr)) || e.family === "tv"))) return flagName(e);
  return i ? classLabel(i, e.rds) : null;
}

/** Why a row stays unchecked, when it is not just waiting its turn. */
const UNCHECKED: Record<Unchecked, string | null> = {
  queued: null,
  get weak() { return tr("too weak to check"); },
  get brief() { return tr("heard only for a moment"); },
  get wide() { return tr("too wide for the radio to record"); },
};

/** A recording, which has its name on top of the page: nothing else plays beside it. */
const isFile = (radio: string): boolean => {
  const kind = kindOfId(radio);
  return kind !== null && !!RADIOS[kind].file;
};

/** What a decoder read, else how the signal looks: one line under the name. */
export function entryFacts(e: Entry): string {
  return [
    readings(e) || [formatWidth(shownWidth(e)), kindShort(e.s), !e.identity && UNCHECKED[store.uncheckedWhy(e.s, e.radio)]].filter(Boolean).join(", "),
    e.radio !== DEFAULT_RADIO && !isFile(e.radio) && radioLabel(e.radio),
    e.heardAt !== undefined && tr("found {when}", { when: ago(e.heardAt) }),
  ]
    .filter(Boolean)
    .join(", ");
}

function readings(e: Entry): string {
  const i = e.identity;
  const text = radioText(e.rds);
  if (text) return text;
  if (!i) return "";
  if (i.ism?.devices.length) {
    const ds = i.ism.devices;
    return ds.length === 1
      ? // the names of LoRa nodes, meters, Zigbee and Z-Wave networks, Sigfox devices and aircraft have the identity in them (classLabel)
        [!["lora", "wmbus", "wpan", "zwave", "sigfox", "elrs", "adsl"].includes(i.class) && ismIdentity(ds[0].message), ...ismFacts(ds[0].message).slice(0, 3)].filter(Boolean).join(", ")
      : ds.map((d) => [ismModel(d.message), ismIdentity(d.message)].filter(Boolean).join(" ")).join(", ");
  }
  if (i.dect) return i.dect.bases.map((b) => `RFPI ${b.rfpi}`).join(", ");
  if (i.tetra)
    return [country(i.tetra.mcc), tr("colour {n}", { n: i.tetra.colour }), i.tetra.sysinfo && tr("area {n}", { n: i.tetra.sysinfo.location_area })].filter(Boolean).join(", ");
  if (i.adsb?.aircraft.length) return i.adsb.aircraft.map((a) => a.callsign || a.icao).join(", ");
  if (i.adsb?.mode_ac?.length) return i.adsb.mode_ac.map((m) => m.code).join(", ");
  if (i.uat) return i.uat.aircraft.map((a) => a.callsign || a.icao).join(", ");
  if (i.pager) return pagerFacts(i.pager).join(", ");
  if (i.class === "sstv") return i.evidence.find((e) => e.key === "sstv_pulses")?.detail ?? "";
  if (i.class === "sarsat") return i.evidence.find((e) => e.key === "sarsat_bursts")?.detail ?? "";
  if (i.argos) return i.argos.platforms.map((p) => p.id).join(", ");
  if (i.eot) return i.eot.units.map((u) => `${u.unit} ${eotFacts(u)[0]}`).join(", ");
  if (i.mpt1327) return tr("system {n}", { n: i.mpt1327.system });
  if (i.r09) return transportFacts(i.r09);
  if (i.tetrapol) return tetrapolFacts(i.tetrapol);
  if (i.dsc) return [...new Set(i.dsc.calls.map((c) => station(c.from)))].join(", ");
  if (i.packet) return i.packet.stations.map((s) => s.call).join(", ");
  // the first label is the name already
  if (i.drm) return ["DRM", ...i.drm.services.map(serviceName).filter((n) => n !== drmName(i.drm!))].join(", ");
  if (i.class === "cdr" && i.cdr) return ["CDR", ...i.cdr.programmes.map(programmeName)].join(", ");
  if (i.hd) return ["HD Radio", hdPrograms(i.hd)].filter(Boolean).join(", ");
  if (i.geosat) return trn(i.geosat.files.length, "{n} kind of file", "{n} kinds of files");
  if (i.meteor) return trn(i.meteor.apids.length, "{n} instrument channel", "{n} instrument channels");
  if (i.orbcomm) return trn(i.orbcomm.satellites.length, "satellite {list}", "satellites {list}", { list: i.orbcomm.satellites.join(", ") });
  if (i.iridium?.satellites.length) return trn(i.iridium.satellites.length, "satellite {list}", "satellites {list}", { list: i.iridium.satellites.map((s) => s.id).join(", ") });
  if (i.fmVoice) return fmVoiceFacts(i.fmVoice).join(", ");
  if (i.dme) return dmeFacts(i.dme).join(", ");
  if (i.video) return videoFacts(i.video).join(", ");
  if (i.radar) return radarFacts(i.radar).join(", ");
  if (i.v2x) return v2xFacts(i.v2x).join(", ");
  if (i.ble) return bleSummary(i.ble);
  const sib = i.lte?.cell?.sib1;
  if (sib) return `TAC ${sib.tac}, eNodeB ${sib.enb_id}-${sib.local_cell}, PCI ${i.lte!.cell!.pci}`;
  if (i.nr) {
    const s = i.nr.sib1;
    return [s?.tac != null && `TAC ${s.tac}`, s && `NCI ${s.cell_id}`, `PCI ${[i.nr.pci, ...i.nr.others].join(", ")}`].filter(Boolean).join(", ");
  }
  if (i.umts) {
    const c = i.umts;
    return [c.lac !== null && `LAC ${c.lac}`, umtsCellName(c), `PSC ${[c.code, ...c.others].join(", ")}`].filter(Boolean).join(", ");
  }
  if (i.nbiot) {
    const c = i.nbiot;
    return [c.tac !== null && `TAC ${c.tac}`, c.enb_id !== null && c.cell_id !== null && `eNodeB ${c.enb_id}-${c.cell_id % 256}`, `PCI ${[c.pci, ...c.others].join(", ")}`].filter(Boolean).join(", ");
  }
  if (i.lte?.cells.length) return `PCI ${i.lte.cells.map((c) => c.pci).join(", ")}${i.lte.earfcn !== null ? `, EARFCN ${i.lte.earfcn}` : ""}`;
  return "";
}

/** "AirPlay, iPhone/iPad/Mac ×2, Find My": the kinds of devices heard, most frequent first. */
function bleSummary(ble: BleReport): string {
  const n = new Map<string, number>();
  for (const d of ble.devices) n.set(d.category, (n.get(d.category) ?? 0) + 1);
  return [...n]
    .sort((a, b) => b[1] - a[1])
    .map(([k, c]) => `${categoryLabel(k)}${c > 1 ? ` ×${c}` : ""}`)
    .join(", ");
}
