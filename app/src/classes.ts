// User-facing names for what the classifier (dsp/src/classify.rs) returns. Keys stay stable; the words live
// here, translated through i18n.ts, so another language is a dictionary, not a change in the DSP.
import { getLang, num, tr, trn } from "./i18n.ts";
import type { AdsbReport, AtscReport, BleReport, Classification, DabReport, DvbsReport, Dvbt2Report, DvbtReport, Evidence, IsdbtReport, IsmDevice, LteCarrier, NbiotCell, NrCell, RdsStation, TetraCell, UmtsCell, VideoReport, WifiNetwork } from "./radio/protocol.ts";
import { stationName } from "./bulletins.ts";
import { nrBand, umtsBand } from "./carriers.ts";
import { ismIdentity, ismModel } from "./ism.ts";
import { isMeter } from "./meters.ts";
import { mainNetwork, ssidLabel } from "./wifi.ts";
import { operatorName } from "./plmn.ts";
import { pulsesText } from "./radars.ts";

export type Family =
  | "broadcast"
  | "tv"
  | "cellular"
  | "wifi"
  | "aviation"
  | "data"
  | "voice"
  | "carrier"
  | "unknown"
  | "pending";

// labels are getters, so whoever reads FAMILIES[f].label gets the current language
export const FAMILIES: Record<Family, { label: string }> = {
  broadcast: { get label() { return tr("Radio"); } },
  tv: { get label() { return tr("TV"); } },
  cellular: { get label() { return tr("Cellular networks"); } },
  wifi: { get label() { return tr("Wi-Fi and Bluetooth"); } },
  aviation: { get label() { return tr("Aviation"); } },
  data: { get label() { return tr("Data and sensors"); } },
  voice: { get label() { return tr("Two-way radio"); } },
  carrier: { get label() { return tr("Carriers"); } },
  unknown: { get label() { return tr("Unrecognised"); } },
  pending: { get label() { return tr("Not checked yet"); } },
};

// getters for the same reason; names that are the same in every language are plain strings
const CLASS_LABELS: Record<string, string> = {
  get fm_broadcast() { return tr("FM broadcast"); },
  get fm_broadcast_mono() { return tr("FM broadcast (mono)"); },
  get fm_wide() { return tr("Wideband FM (not broadcast)"); },
  get ofdm_lte_nr() { return tr("LTE or 5G"); },
  lte: "LTE",
  nr: "5G",
  nbiot: "NB-IoT",
  umts: "3G",
  ble: "Bluetooth LE",
  btc: "Bluetooth Classic",
  get adsl() { return tr("Light aircraft (ADS-L)"); },
  get adsb() { return tr("Aircraft (ADS-B)"); },
  get tetra() { return tr("TETRA network"); },
  get dect() { return tr("DECT phone base"); },
  get ism_device() { return tr("Sensor or remote"); },
  lora: "LoRa",
  wmbus: "Wireless M-Bus",
  get wpan() { return tr("Zigbee or Thread"); },
  zwave: "Z-Wave",
  sigfox: "Sigfox",
  elrs: "ExpressLRS",
  gsm: "GSM",
  dmr: "DMR",
  dstar: "D-STAR",
  ysf: "System Fusion (YSF)",
  p25: "P25",
  nxdn: "NXDN",
  dpmr: "dPMR",
  m17: "M17",
  get radiosonde() { return tr("Radiosonde"); },
  get pocsag() { return tr("Pagers (POCSAG)"); },
  get flex() { return tr("Pagers (FLEX)"); },
  get eot() { return tr("End-of-train device"); },
  get uat() { return tr("Aircraft (UAT)"); },
  get meteor_lrpt() { return tr("Meteor weather satellite"); },
  get geosat() { return tr("Geostationary weather satellite"); },
  get orbcomm() { return tr("Orbcomm satellite"); },
  get iridium() { return tr("Iridium satellite"); },
  gps: "GPS",
  beidou: "BeiDou",
  glonass: "GLONASS",
  get gnss_jammer() { return tr("GNSS jammer"); },
  get chirp() { return tr("Frequency sweep"); },
  get radar_surveillance() { return tr("Surveillance radar"); },
  get radar_marine() { return tr("Marine radar"); },
  get radar_weather() { return tr("Weather radar"); },
  get radar_oth() { return tr("Over-the-horizon radar"); },
  get ssr() { return tr("Secondary radar"); },
  get radar() { return tr("Pulse radar"); },
  get v2x() { return tr("Vehicles (V2X)"); },
  get fm_voice() { return tr("FM voice"); },
  get ssb_voice() { return tr("SSB voice"); },
  sstv: "SSTV",
  dme: "DME",
  tacan: "TACAN",
  vdl2: "VDL2 (ACARS)",
  acars: "ACARS",
  hfdl: "HFDL",
  get ais() { return tr("Ships (AIS)"); },
  get dsc() { return tr("Ship calls (DSC)"); },
  get mpt1327() { return tr("Trunked radio network (MPT 1327)"); },
  get r09() { return tr("Buses and trams (R09)"); },
  get tetrapol() { return tr("TETRAPOL network"); },
  get sarsat() { return tr("Distress beacon (406 MHz)"); },
  get homing() { return tr("Distress beacon (homing)"); },
  get argos() { return tr("Argos transmitter"); },
  get packet() { return tr("Packet radio (9600 bit/s)"); },
  get vor() { return tr("VOR beacon"); },
  ils_loc: "ILS",
  get ils_gs() { return tr("ILS glide path"); },
  get marker() { return tr("Marker beacon"); },
  get ndb() { return tr("Non-directional beacon (NDB)"); },
  get ofdm_wifi() { return tr("Wi-Fi"); },
  get wifi_beacons() { return tr("Wi-Fi access point"); },
  get wifi() { return tr("Wi-Fi"); },
  wifi_dsss: "Wi-Fi 802.11b",
  get ofdm_dab() { return tr("Digital DAB+ radio"); },
  get drm() { return tr("Digital DRM radio"); },
  get cdr() { return tr("Digital CDR radio"); },
  hd_radio: "HD Radio",
  get analog_tv() { return tr("Analogue TV"); },
  get fm_video() { return tr("Analogue video (FM)"); },
  get dab() { return tr("DAB+ multiplex"); },
  dvbt2: "DVB-T2",
  dvbt: "DVB-T",
  isdbt: "ISDB-T",
  atsc: "ATSC 1.0",
  atsc3: "ATSC 3.0",
  dtmb: "DTMB",
  dvbs: "DVB-S",
  dvbs2: "DVB-S2",
  get ofdm_dvbt() { return tr("OFDM like DVB-T"); },
  get ofdm() { return tr("Unknown OFDM"); },
  get fsk_packets() { return tr("FSK bursts"); },
  get fsk_continuous() { return tr("Continuous FSK"); },
  get psk_packets() { return tr("PSK bursts"); },
  get psk_continuous() { return tr("Continuous PSK"); },
  am: "AM",
  get am_voice() { return tr("AM voice"); },
  get am_broadcast() { return tr("AM radio"); },
  get carrier() { return tr("Unmodulated carrier"); },
  get narrow_constant() { return tr("Narrow FM (voice or data)"); },
  get narrow_constant_bursts() { return tr("Narrow bursts (FM or FSK)"); },
  get tdma_bursts() { return tr("TDMA bursts"); },
  get unknown() { return tr("Unidentified"); },
};

/** The satellite navigation signals dsp/src/classify.rs names a sweep across, by their centre in MHz. */
const GNSS_BANDS: Record<number, string> = {
  1176.45: "L5/E5a",
  1207.14: "E5b",
  1227.6: "L2",
  1246: "GLONASS G2",
  1268.52: "B3",
  1278.75: "E6",
  1561.098: "B1I",
  1575.42: "L1/E1",
  1602: "GLONASS G1",
};

export function classLabel(
  c: Classification & { lte?: LteCarrier; nr?: NrCell; nbiot?: NbiotCell; umts?: UmtsCell; ble?: BleReport; adsb?: AdsbReport; tetra?: TetraCell; ism?: { devices: IsmDevice[] }; wifi?: { networks: WifiNetwork[] }; dab?: DabReport; dvbt2?: Dvbt2Report; dvbt?: DvbtReport; isdbt?: IsdbtReport; atsc?: AtscReport; dvbs?: DvbsReport; video?: VideoReport },
  rds?: RdsStation | null,
): string {
  if (c.class === "ism_device" && c.ism?.devices.length) {
    const models = [...new Set(c.ism.devices.map((d) => ismModel(d.message)))];
    return models.length === 1 ? models[0] : trn(c.ism.devices.length, "{n} device (rtl_433)", "{n} devices (rtl_433)");
  }
  if (c.class === "lora" && c.ism?.devices.length) {
    const ds = c.ism.devices;
    return ds.length === 1 ? [ismModel(ds[0].message), ismIdentity(ds[0].message)].filter(Boolean).join(" ") : trn(ds.length, "LoRa, {n} device", "LoRa, {n} devices");
  }
  if (c.class === "wmbus" && c.ism?.devices.length) {
    const ds = c.ism.devices;
    if (ds.length === 1) return [ismModel(ds[0].message), ismIdentity(ds[0].message)].join(" ");
    // LoRa nodes share the band, and one saved signal may have heard both
    return ds.every((d) => isMeter(d.message)) ? trn(ds.length, "{n} meter", "{n} meters") : trn(ds.length, "{n} device", "{n} devices");
  }
  if (c.class === "wpan" && c.ism?.devices.length) {
    const ds = c.ism.devices;
    return ds.length === 1 ? [ismModel(ds[0].message), ismIdentity(ds[0].message)].join(" ") : trn(ds.length, "Zigbee and Thread, {n} network", "Zigbee and Thread, {n} networks");
  }
  if (c.class === "zwave" && c.ism?.devices.length) {
    const ds = c.ism.devices;
    return ds.length === 1 ? [ismModel(ds[0].message), ismIdentity(ds[0].message)].join(" ") : trn(ds.length, "Z-Wave, {n} network", "Z-Wave, {n} networks");
  }
  if (c.class === "sigfox" && c.ism?.devices.length) {
    const ds = c.ism.devices;
    return ds.length === 1 ? [ismModel(ds[0].message), ismIdentity(ds[0].message)].join(" ") : trn(ds.length, "Sigfox, {n} device", "Sigfox, {n} devices");
  }
  if (c.class === "elrs" && c.ism?.devices.length) {
    const ds = c.ism.devices;
    return ds.length === 1 ? [ismModel(ds[0].message), ismIdentity(ds[0].message)].join(" ") : trn(ds.length, "ExpressLRS, {n} link", "ExpressLRS, {n} links");
  }
  if (c.class === "btc" && c.ism?.devices.length) return trn(c.ism.devices.length, "Bluetooth Classic, {n} connection", "Bluetooth Classic, {n} connections");
  if (c.class === "adsl" && c.ism?.devices.length) {
    const ds = c.ism.devices;
    return ds.length === 1 ? [ismModel(ds[0].message), ismIdentity(ds[0].message)].join(" ") : trn(ds.length, "{n} aircraft (ADS-L)", "{n} aircraft (ADS-L)");
  }
  if (c.class === "tetra" && c.tetra) return `TETRA ${c.tetra.mcc}/${c.tetra.mnc}`;
  if (c.class === "adsb" && c.adsb?.aircraft.length) return trn(c.adsb.aircraft.length, "{n} aircraft (ADS-B)", "{n} aircraft (ADS-B)");
  if (c.evidence.some((e) => e.key === "image_suspect")) {
    return tr("{label} (mirror image)", { label: classLabel({ ...c, evidence: c.evidence.filter((e) => e.key !== "image_suspect") }, rds) });
  }
  if (c.class === "fm_broadcast" && stationName(rds)) return `${stationName(rds)} (FM)`;
  if (c.class === "ble" && c.ble) return trn(c.ble.devices.length, "Bluetooth LE, {n} device", "Bluetooth LE, {n} devices");
  if (c.class === "lte" && c.lte) {
    const plmn = c.lte.cell?.sib1?.plmns[0];
    const name = plmn ? `LTE ${operatorName(plmn.mcc, plmn.mnc).replace(/ \(.*\)$/, "")}` : "LTE";
    return c.lte.band ? tr("{name}, band {band}", { name, band: c.lte.band }) : name;
  }
  if (c.class === "nr" && c.nr) {
    const plmn = c.nr.sib1?.plmns[0];
    const name = plmn ? `5G ${operatorName(plmn.mcc, plmn.mnc).replace(/ \(.*\)$/, "")}` : "5G";
    const band = nrBand(c.nr);
    return band ? tr("{name}, band {band}", { name, band }) : name;
  }
  if (c.class === "umts" && c.umts) {
    const plmn = c.umts.plmn;
    const name = plmn ? `3G ${operatorName(plmn.mcc, plmn.mnc).replace(/ \(.*\)$/, "")}` : "3G";
    return tr("{name}, band {band}", { name, band: umtsBand(c.umts) });
  }
  if (c.class === "nbiot" && c.nbiot) {
    const plmn = c.nbiot.plmns[0];
    return plmn ? `NB-IoT ${operatorName(plmn.mcc, plmn.mnc).replace(/ \(.*\)$/, "")}` : "NB-IoT";
  }
  if (c.class === "dvbt2" && c.dvbt2) {
    const mods = [...new Set(c.dvbt2.l1?.plps.map((p) => p.modulation).filter((m) => m !== null))];
    if (mods.length) return `DVB-T2, ${[c.dvbt2.fft, mods.join(" + ")].filter(Boolean).join(", ")}`;
    return `DVB-T2${c.dvbt2.fft ? `, FFT ${c.dvbt2.fft}` : ""}`;
  }
  if (c.class === "dvbt" && c.dvbt) return `DVB-T, ${c.dvbt.mode}, ${c.dvbt.constellation}`;
  if (c.class === "isdbt" && c.isdbt) return `${c.isdbt.sound ? "ISDB-TSB" : "ISDB-T"}, ${c.isdbt.layers.map((l) => l.modulation).join(" + ")}`;
  if ((c.class === "dvbs" || c.class === "dvbs2") && c.dvbs) return `${c.dvbs.system}, ${c.dvbs.modulation}`;
  if (c.class === "atsc") return "ATSC 1.0, 8VSB";
  // the standard as it is written: "PAL B/G", "NTSC M"
  if ((c.class === "analog_tv" || c.class === "fm_video") && c.video) {
    const standard = [c.video.colour, c.video.system].filter(Boolean).join(" ");
    return standard ? `${CLASS_LABELS[c.class]}, ${standard}` : CLASS_LABELS[c.class];
  }
  if (c.class === "dab" && c.dab) {
    const n = c.dab.services.filter((s) => s.label).length;
    const name = c.dab.ensemble ? `${c.dab.ensemble} (DAB+)` : tr("DAB+ multiplex");
    return n ? trn(n, "{name}, {n} station", "{name}, {n} stations", { name }) : name;
  }
  if (c.class === "wifi" && c.wifi?.networks.length) {
    const main = mainNetwork(c.wifi.networks)!;
    // a drone's beacon beside networks has its own place on the card
    const others = c.wifi.networks.filter((n) => !!n.drone === !!main.drone).length - 1;
    const name = main.drone ? ssidLabel(main) : main.ssid !== null ? `Wi-Fi ${ssidLabel(main)}` : tr("Hidden Wi-Fi network");
    return others > 0 ? trn(others, "{name} and {n} other", "{name} and {n} others", { name }) : name;
  }
  return CLASS_LABELS[c.class] ?? c.class;
}

export function confidenceLabel(v: number): string {
  if (v >= 0.9) return tr("certain");
  if (v >= 0.6) return tr("likely");
  return tr("guess");
}

function width(hz: number): string {
  if (hz >= 1e6) return `${num(hz / 1e6, 1)} MHz`;
  if (hz >= 10e3) return `${num(hz / 1e3)} kHz`;
  return `${num(hz / 1e3, 1)} kHz`;
}

/** "… in 0.2 s" with a capture length the decoder put in the detail ("0.2", decimals kept). */
function inSeconds(text: string, detail?: string): string {
  if (!detail) return text;
  return tr("{text} in {s} s", { text, s: num(Number(detail), detail.split(".")[1]?.length ?? 0) });
}

const ms = (v: number) => num(v, v < 10 ? 1 : 0);

/** A label inside a sentence: a capitalised first word goes lower case ("Radio FM" to "radio FM"), acronyms and
 *  names like "Wi-Fi" stay. German keeps it, since its nouns are always capitalised. */
const midSentence = (s: string) => (getLang() !== "de" && /^\p{Lu}\p{Ll}*(\s|$)/u.test(s) ? s[0].toLowerCase() + s.slice(1) : s);

/** One short fact per piece of evidence; null for ones not worth showing. */
export function evidenceText(e: Evidence): string | null {
  switch (e.key) {
    case "width_hz":
      return tr("{width} wide", { width: width(e.value) });
    case "snr_db":
      return e.value > 3 ? tr("{db} dB above noise", { db: num(e.value) }) : null;
    case "duty":
      return tr("on air {pct}% of the time", { pct: num(e.value * 100) });
    case "burst_ms":
      return e.value > 0 ? tr("{ms} ms bursts", { ms: ms(e.value) }) : null;
    case "period_ms":
      return tr("every {ms} ms", { ms: ms(e.value) });
    case "pilot_snr_db":
      return e.value > 10 ? tr("19 kHz stereo pilot") : tr("no stereo pilot");
    case "deviation_khz":
      return tr("{dev} kHz deviation", { dev: num(e.value) });
    case "rds_groups":
      return trn(e.value, "RDS, {n} group", "RDS, {n} groups");
    case "lte_cells":
      return e.detail ? tr("LTE sync, PCI {pci}", { pci: e.detail }) : tr("LTE sync, cell unclear");
    case "lte_sib1":
      return tr("SIB1 decoded, {detail}", { detail: e.detail ?? "" });
    case "nr_cells":
      return tr("5G sync, PCI {pci}", { pci: e.detail ?? "" });
    case "nr_sib1":
      return tr("SIB1 decoded, {detail}", { detail: e.detail ?? "" });
    case "umts_cells":
      return tr("3G sync, scrambling code {code}", { code: e.detail ?? "" });
    case "umts_sib":
      return tr("system information decoded, {detail}", { detail: e.detail ?? "" });
    case "nbiot_cell":
      return tr("NB-IoT sync, PCI {pci}", { pci: e.detail ?? "" });
    case "nbiot_sib1":
      return tr("SIB1 decoded, {detail}", { detail: e.detail ?? "" });
    case "dvbt2_p1": {
      const p1 = trn(e.value, "{n} DVB-T2 P1 symbol", "{n} DVB-T2 P1 symbols");
      return e.detail ? `${p1}, ${e.detail}` : p1;
    }
    case "dvbt_tps":
    case "isdbt_tmcc": {
      const n = e.key === "dvbt_tps" ? trn(e.value, "{n} TPS frame", "{n} TPS frames") : trn(e.value, "{n} TMCC frame", "{n} TMCC frames");
      return e.detail ? `${n}, ${e.detail}` : n;
    }
    case "dvbt_demodulator":
      return tr("Received by the radio's own DVB-T demodulator, {detail}", { detail: e.detail ?? "" });
    case "atsc_fields":
      return trn(e.value, "{n} field sync, 24.2 ms apart", "{n} field syncs, 24.2 ms apart");
    case "atsc3_bootstrap":
      return trn(e.value, "{n} bootstrap of version {version}", "{n} bootstraps of version {version}", { version: e.detail ?? "" });
    case "atsc3_l1":
      return tr("L1 signalling decoded, {detail}", { detail: e.detail ?? "" });
    case "dtmb_frames":
      return [trn(e.value, "{n} frame header", "{n} frame headers"), e.detail].filter(Boolean).join(", ");
    case "cdr_subframes":
      return tr("{ok} of {total} subframes error-free", { ok: num(e.value), total: e.detail ?? "" });
    case "hd_blocks":
      return trn(e.value, "{n} block of station information error-free", "{n} blocks of station information error-free");
    case "atsc_pilot_db":
      return tr("pilot {db} dB above the signal", { db: num(e.value) });
    case "dvbt2_l1":
      return tr("L1 signalling decoded, {detail}", { detail: e.detail ?? "" });
    case "dvbs2_frames":
      return tr("{ok} of {total} frames error-free", { ok: num(e.value), total: e.detail ?? "" });
    case "dvbt_packets":
    case "dvbs_packets":
      return tr("{ok} of {total} transport stream packets error-free", { ok: num(e.value), total: e.detail ?? "" });
    case "dvbt2_fec":
      return tr("{ok} of {total} PLP blocks error-free", { ok: num(e.value), total: e.detail ?? "" });
    case "dvbt2_frame_ms":
      return tr("T2 frame every {ms} ms", { ms: num(e.value, 1) });
    case "dab_frames":
      return trn(e.value, "{n} DAB frame every 96 ms", "{n} DAB frames every 96 ms");
    case "dab_fibs":
      return e.detail
        ? tr("{ok} of {total} FIC blocks error-free", { ok: num(e.value), total: e.detail })
        : trn(e.value, "{n} FIC block error-free", "{n} FIC blocks error-free");
    case "dab_no_null":
      return tr("1 ms rhythm with no null symbol, more likely interference than DAB");
    case "wifi_dsss":
      return inSeconds(trn(e.value, "{n} 802.11b packet", "{n} 802.11b packets"), e.detail);
    case "wifi_ofdm":
      return inSeconds(trn(e.value, "{n} 802.11 OFDM packet", "{n} 802.11 OFDM packets"), e.detail);
    case "wifi_networks":
      return trn(e.value, "beacons from {n} access point", "beacons from {n} access points");
    case "wifi_beacon_ms":
      return tr("beacon every {ms} ms", { ms: num(e.value, 1) });
    case "image_suspect":
      return tr("this service doesn't transmit on {mhz} MHz, probably a mirror image", { mhz: num(e.value, 1) });
    case "out_of_service_range":
      return tr("looks like {service}, which doesn't transmit on {mhz} MHz", {
        service: midSentence(CLASS_LABELS[e.detail ?? ""] ?? tr("a known service")),
        mhz: num(e.value, 1),
      });
    case "am_speech":
      return tr("speech, {pct}% modulation", { pct: num(e.value * 100) });
    case "am_audio":
      return tr("audio, {pct}% modulation", { pct: num(e.value * 100) });
    case "am_carrier_share":
      return e.value < 0.95 ? tr("carrier only while talking ({pct}% of the time)", { pct: num(e.value * 100) }) : tr("carrier always on");
    case "am_no_speech":
      return tr("no speech in the capture");
    case "video_lines":
      return trn(e.value, "{n} line", "{n} lines");
    case "video_sync_us":
      return tr("line sync {us} µs", { us: num(e.value, 1) });
    case "video_colour":
      return tr("colour {system}", { system: e.detail ?? "" });
    case "pulse_code": {
      const msgs = trn(e.value, "pulse analysis, {n} packet", "pulse analysis, {n} packets");
      return e.detail ? `${msgs} (${e.detail.replace(/_/g, " ")})` : msgs;
    }
    case "rtl433": {
      const msgs = trn(e.value, "rtl_433, {n} message", "rtl_433, {n} messages");
      return e.detail ? `${msgs} (${e.detail})` : msgs;
    }
    case "lora_packets": {
      const n = trn(e.value, "{n} LoRa packet", "{n} LoRa packets");
      return e.detail ? `${n} (${e.detail})` : n;
    }
    case "wmbus_telegrams":
      return trn(e.value, "{n} Wireless M-Bus telegram, mode {mode}", "{n} Wireless M-Bus telegrams, mode {mode}", { mode: e.detail ?? "" });
    case "lora_sync":
      return tr("sync word {word}", { word: e.detail ?? "" });
    case "dect_sync":
      return e.detail && Number(e.detail) > 0
        ? trn(e.value, "{n} DECT sync field, {ok} error-free", "{n} DECT sync fields, {ok} error-free", { ok: e.detail })
        : trn(e.value, "{n} DECT sync field", "{n} DECT sync fields");
    case "vdl2_frames": {
      const frames = trn(e.value, "{n} VDL2 frame", "{n} VDL2 frames");
      const planes = Number(e.detail);
      return e.detail && e.detail !== "0" ? `${frames}, ${trn(planes, "{n} aircraft", "{n} aircraft")}` : frames;
    }
    case "acars_messages": {
      const messages = trn(e.value, "{n} ACARS message", "{n} ACARS messages");
      const planes = Number(e.detail);
      return planes ? `${messages}, ${trn(planes, "{n} aircraft", "{n} aircraft")}` : messages;
    }
    case "hfdl_bursts":
      return `${trn(e.value, "{n} HFDL burst", "{n} HFDL bursts")} (${e.detail ?? ""})`;
    case "ais_messages":
      return `${trn(e.value, "{n} AIS message", "{n} AIS messages")}, ${trn(Number(e.detail), "{n} station", "{n} stations")}`;
    case "drm_blocks":
      return `${trn(e.value, "{n} FAC block", "{n} FAC blocks")}, ${trn(Number(e.detail), "{n} SDC block", "{n} SDC blocks")}`;
    case "mpt1327_slots":
      return trn(e.value, "{n} MPT 1327 slot, system {system}", "{n} MPT 1327 slots, system {system}", { system: e.detail ?? "" });
    case "r09_telegrams":
      return trn(e.value, "{n} telegram", "{n} telegrams");
    case "tetrapol_frames":
      return trn(e.value, "{n} TETRAPOL frame of {all}", "{n} TETRAPOL frames of {all}", { all: e.detail ?? "" });
    case "dsc_calls":
      return `${trn(e.value, "{n} DSC call", "{n} DSC calls")}, ${trn(Number(e.detail), "{n} station", "{n} stations")}`;
    case "ssb_pitch":
      return tr("speech, {side}, pitch {hz} Hz", { side: (e.detail ?? "").toUpperCase(), hz: num(e.value) });
    case "homing_slides": {
      const [from, to] = (e.detail ?? "").split(" ");
      return tr("tone sliding from {from} to {to} Hz, {rate} times a second", { from: num(Number(from)), to: num(Number(to)), rate: num(e.value, 1) });
    }
    case "packet_frames": {
      const n = trn(e.value, "{n} AX.25 frame", "{n} AX.25 frames");
      return e.detail ? `${n} (${e.detail})` : n;
    }
    case "modeac_codes": {
      const n = trn(e.value, "{n} Mode A/C code", "{n} Mode A/C codes");
      return e.detail ? `${n} (${e.detail})` : n;
    }
    case "wpan_frames":
      return trn(e.value, "{n} IEEE 802.15.4 frame", "{n} IEEE 802.15.4 frames");
    case "zwave_frames":
      return trn(e.value, "{n} Z-Wave frame", "{n} Z-Wave frames");
    case "sigfox_frames":
      return trn(e.value, "{n} Sigfox frame", "{n} Sigfox frames");
    case "elrs_packets":
      return trn(e.value, "{n} ExpressLRS packet", "{n} ExpressLRS packets");
    case "btc_packets":
      return trn(e.value, "{n} Bluetooth Classic packet", "{n} Bluetooth Classic packets");
    case "adsl_packets":
      return trn(e.value, "{n} ADS-L packet", "{n} ADS-L packets");
    case "pager_batches": {
      // "POCSAG 1200": a batch of POCSAG, a frame of FLEX
      const [protocol, rate] = (e.detail ?? "").split(" ");
      return protocol === "FLEX"
        ? trn(e.value, "{n} FLEX frame, {rate} symbols/s", "{n} FLEX frames, {rate} symbols/s", { rate: rate ?? "" })
        : trn(e.value, "{n} POCSAG batch, {rate} bit/s", "{n} POCSAG batches, {rate} bit/s", { rate: rate ?? "" });
    }
    case "pager_pages":
      return trn(e.value, "{n} page", "{n} pages");
    case "eot_packets":
      return `${trn(e.value, "{n} end-of-train packet", "{n} end-of-train packets")}, ${trn(Number(e.detail), "{n} device", "{n} devices")}`;
    case "sarsat_bursts":
      return trn(e.value, "{n} message of a distress beacon", "{n} messages of distress beacons");
    case "argos_bursts":
      return trn(e.value, "{n} message of an Argos transmitter", "{n} messages of Argos transmitters");
    case "uat_frames": {
      const frames = trn(e.value, "{n} UAT frame", "{n} UAT frames");
      const planes = Number(e.detail);
      return planes ? `${frames}, ${trn(planes, "{n} aircraft", "{n} aircraft")}` : frames;
    }
    case "uat_uplinks":
      return trn(e.value, "{n} ground station uplink", "{n} ground station uplinks");
    case "lrpt_frames":
      return trn(e.value, "{n} LRPT frame", "{n} LRPT frames");
    case "geosat_frames":
      return trn(e.value, "{n} frame of {name}", "{n} frames of {name}", { name: e.detail ?? "HRIT" });
    case "orbcomm_packets":
      return e.detail
        ? trn(e.value, "{n} Orbcomm packet, satellite {sat}", "{n} Orbcomm packets, satellite {sat}", { sat: e.detail })
        : trn(e.value, "{n} Orbcomm packet", "{n} Orbcomm packets");
    case "ctcss_hz":
      return `CTCSS ${num(e.value, 1)} Hz`;
    case "dcs_code": {
      const code = `DCS ${(e.detail ?? "").replace(/I$/, "")}`;
      return e.detail?.endsWith("I") ? tr("{code} inverted", { code }) : code;
    }
    case "sstv_pulses":
      return tr("a picture in {mode}", { mode: e.detail ?? "" });
    case "selcall":
      return tr("selective call ({system})", { system: e.detail ?? "" });
    case "fm_speech":
      return tr("speech");
    case "deviation_khz":
      return tr("deviation {khz} kHz", { khz: num(e.value, 1) });
    case "dme_pairs": {
      // "84Y 30 µs"
      const [channel] = (e.detail ?? "").split(" ");
      return `${tr("{rate} pulse pairs/s", { rate: num(e.value) })}, ${tr("channel {ch}", { ch: channel })}`;
    }
    case "tacan_15hz":
      return tr("TACAN bearing signal");
    case "iridium_frames":
      return e.detail
        ? trn(e.value, "{n} ring alert, satellite {sat}", "{n} ring alerts, satellite {sat}", { sat: e.detail })
        : trn(e.value, "{n} ring alert", "{n} ring alerts");
    case "radar_prf":
      return pulsesText({ prf_hz: e.value, pri_us: Array.from({ length: Number(e.detail) || 1 }), jittered: e.detail === "jitter" });
    case "radar_rotation_s":
      return tr("turns every {s} s", { s: num(e.value, 1) });
    case "radar_slower_s":
      return tr("turns slower than every {s} s", { s: Math.floor(e.value) });
    case "radar_width_us":
      return tr("pulses {us} µs long", { us: num(e.value, 1) });
    case "ssr_modes":
      return tr("modes {list}", { list: e.detail ?? "" });
    case "v2x_packets": {
      // "ITS-G5 4": the standard and how many stations
      const [standard, n] = (e.detail ?? "").split(" ");
      return `${trn(e.value, "{n} {standard} packet", "{n} {standard} packets", { standard: standard ?? "" })}, ${trn(Number(n), "{n} station", "{n} stations")}`;
    }
    case "gnss_satellites":
      return trn(e.value, "{n} satellite", "{n} satellites");
    case "sweep_span_hz":
      return e.value < 1e6 ? tr("sweeps {khz} kHz", { khz: num(e.value / 1e3) }) : tr("sweeps {mhz} MHz", { mhz: num(e.value / 1e6, 1) });
    case "sweep_period_us":
      return e.value >= 1e3 ? tr("{n} times a second", { n: num(1e6 / e.value) }) : tr("every {us} µs", { us: num(e.value, 1) });
    case "gnss_band":
      // the value went through an f32
      return tr("across {band}", { band: Object.entries(GNSS_BANDS).find(([mhz]) => Math.abs(Number(mhz) - e.value) < 0.01)?.[1] ?? `${num(e.value, 2)} MHz` });
    case "iridium_bursts":
      return trn(e.value, "{n} Iridium burst", "{n} Iridium bursts");
    case "sonde_frames":
      return trn(e.value, "{n} frame, sonde {serial}", "{n} frames, sonde {serial}", { serial: e.detail ?? "" });
    case "sonde_unnamed":
      return e.detail === "Horus" ? tr("beginning of a Horus Binary packet") : tr("frames of a {kind} sonde", { kind: e.detail ?? "" });
    case "sonde_alt":
      return tr("altitude {alt} m", { alt: num(e.value) });
    case "dmr_sync": {
      const roles: Record<string, string> = { bs: tr("repeater"), ms: tr("handhelds"), direct: tr("direct mode") };
      const modes = (e.detail ?? "").split(",").map((x) => roles[x] ?? x).join(", ");
      return trn(e.value, "{n} DMR burst ({modes})", "{n} DMR bursts ({modes})", { modes });
    }
    case "voice_frames":
      return trn(e.value, "{n} {mode} frame", "{n} {mode} frames", { mode: e.detail ?? "" });
    case "dmr_cc":
      return tr("colour code {cc}", { cc: e.value });
    case "dmr_calls":
    case "voice_calls":
      return trn(e.value, "{n} call with a header", "{n} calls with a header");
    case "gsm_sch":
      return trn(e.value, "{n} GSM sync burst, BSIC {bsic}", "{n} GSM sync bursts, BSIC {bsic}", { bsic: e.detail ?? "" });
    case "gsm_cell":
      return tr("system information, network {network}", { network: e.detail ?? "" });
    case "vor_radial":
      return tr("radial {deg}°", { deg: num(e.value) });
    case "ils_ddm": {
      const ddm = num(e.value * 100, 1);
      if (Math.abs(e.value) < 0.005) return tr("DDM {ddm}%, on the runway centreline", { ddm });
      return e.value > 0 ? tr("DDM {ddm}%, left of the centreline", { ddm }) : tr("DDM {ddm}%, right of the centreline", { ddm });
    }
    case "gs_tones":
      return tr("90 and 150 Hz tones, {pct}% together", { pct: num(e.value * 100) });
    case "marker_tone":
      return e.detail === "outer" ? tr("keys a 400 Hz tone") : e.detail === "middle" ? tr("keys a 1300 Hz tone") : tr("keys a 3000 Hz tone");
    case "navaid_ident":
      return trn(e.value, "Morse ident {ident}, heard once", "Morse ident {ident}, heard {n} times", { ident: e.detail ?? "" });
    case "tetra_bsch":
      return inSeconds(trn(e.value, "{n} TETRA sync block", "{n} TETRA sync blocks"), e.detail);
    case "adsb_frames":
      return inSeconds(trn(e.value, "{n} Mode S frame", "{n} Mode S frames"), e.detail);
    case "adsb_aircraft":
      return trn(e.value, "{n} aircraft", "{n} aircraft");
    case "ble_packets":
      return inSeconds(trn(e.value, "{n} BLE packet", "{n} BLE packets"), e.detail);
    case "ble_devices": {
      const addresses = trn(e.value, "{n} address", "{n} addresses");
      const radios = Number(e.detail);
      return e.detail ? `${addresses}, ${trn(radios, "about {n} transmitter", "about {n} transmitters")}` : addresses;
    }
    case "ofdm_tu_us": {
      const us = num(e.value, e.value < 100 ? 1 : 0);
      // the decoder names standards in English ("DAB mode I", "ISDB-T mode 3"); only "mode" needs words
      const standard = e.detail?.replace(/\bmode\b/, tr("mode"));
      return standard ? tr("OFDM, {us} µs symbol, like {standard}", { us, standard }) : tr("OFDM, {us} µs symbol", { us });
    }
    case "ofdm_tg_us":
      return tr("{us} µs guard interval", { us: num(e.value, 1) });
    case "ofdm_score":
      return null;
    case "fsk_levels":
      return e.detail ?? `${e.value}-FSK`;
    case "modulation":
      return e.detail ?? null;
    case "fsk_deviation_hz":
      return tr("±{width} deviation", { width: width(e.value) });
    case "symbol_rate":
      return e.value >= 1000 ? tr("{k}k symbols/s", { k: num(e.value / 1000, 1) }) : tr("{rate} symbols/s", { rate: num(e.value) });
    case "carrier_db":
      return tr("carrier at the centre, {db} dB", { db: num(e.value) });
    case "envelope_cv":
      return e.value < 0.2 ? tr("constant envelope") : e.value > 0.45 ? tr("varying envelope") : null;
    default:
      return null;
  }
}

/** Programme types. RDS (Europe and most of the world) and RBDS (North America) use different tables; genre
 *  names kept in English everywhere are plain strings. */
const ptyRds = () => [
  tr("none"), tr("news"), tr("current affairs"), tr("information"), tr("sport"), tr("education"), tr("drama"),
  tr("culture"), tr("science"), tr("varied"), "pop", "rock", tr("easy listening"), tr("light classical"),
  tr("serious classical"), tr("other music"), tr("weather"), tr("finance"), tr("children's"), tr("social affairs"),
  tr("religion"), tr("phone-in"), tr("travel"), tr("leisure"), "jazz", "country", tr("national music"), "oldies",
  "folk", tr("documentary"), tr("alarm test"), tr("alarm"),
];
const ptyRbds = (): (string | null)[] => [
  tr("none"), tr("news"), tr("information"), tr("sport"), "talk", "rock", "classic rock", "adult hits", "soft rock",
  "top 40", "country", "oldies", "soft", "nostalgia", "jazz", tr("classical"), "R&B", "soft R&B", tr("foreign language"),
  tr("religious music"), tr("religious talk"), tr("personality"), "public", "college", tr("talk in Spanish"), tr("music in Spanish"), "hip-hop", null, null,
  tr("weather"), tr("alarm test"), tr("alarm"),
];

export function ptyName(code: number | null, rbds: boolean): string | null {
  if (code === null) return null;
  return (rbds ? ptyRbds() : ptyRds())[code] ?? null;
}

/** An RDS station's country, from its PI country code and the extended country code (IEC 62106), in the user's
 *  language. Seeded with the combinations we are sure of; an unknown pair shows no country rather than a guess. */
const RDS_ISO: Record<string, string> = { "3-e2": "PL" };
export function rdsCountry(pi: number, ecc?: number | null): string | null {
  if (ecc == null) return null;
  const iso = RDS_ISO[`${(pi >> 12).toString(16)}-${ecc.toString(16)}`];
  return iso ? (new Intl.DisplayNames([getLang()], { type: "region" }).of(iso) ?? iso) : null;
}
