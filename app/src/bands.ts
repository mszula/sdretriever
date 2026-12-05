// Band plans for hints and for the map's allocation chart, one per kind of region (region.ts picks it): Europe
// (CEPT), the USA and Canada (FCC), and for everywhere
// else only what is the same the world over. Each band has a category for colour and grouping. Labels are
// English, translated where shown (src/locales).
import { msg, num, tr } from "./i18n.ts";
import { region, type PlanId } from "./region.ts";

export type Category =
  | "broadcast"
  | "tv"
  | "cellular"
  | "aviation"
  | "iot"
  | "services"
  | "amateur"
  | "space"
  | "radar"
  | "wifi"
  | "other";

/** Service colours in the spirit of a printed frequency allocation chart, tuned for a light background. */
export const CATEGORIES: Record<Category, { readonly label: string; color: string }> = {
  broadcast: { get label() { return tr("Radio"); }, color: "#e39a0b" },
  tv: { get label() { return tr("TV"); }, color: "#8a55d6" },
  cellular: { get label() { return tr("Mobile networks"); }, color: "#2f7de1" },
  aviation: { get label() { return tr("Aviation"); }, color: "#0e9e96" },
  iot: { get label() { return tr("IoT and ISM"); }, color: "#4e9f3d" },
  services: { get label() { return tr("Services and radio"); }, color: "#dd4b33" },
  amateur: { get label() { return tr("Amateur radio and PMR"); }, color: "#c9a400" },
  space: { get label() { return tr("Satellites and navigation"); }, color: "#5966e8" },
  radar: { get label() { return tr("Radars"); }, color: "#c04482" },
  wifi: { get label() { return tr("Wi-Fi and Bluetooth"); }, color: "#de5fa8" },
  other: { get label() { return tr("Outside the band plan"); }, color: "#8a94a6" },
};

/** A band; `label` reads in the current language. */
export type Band = { lo: number; hi: number; readonly label: string; category: Category };

const b = (lo: number, hi: number, source: string, category: Category): Band => ({
  lo,
  hi,
  category,
  get label() {
    return tr(source);
  },
});

/** Europe, MHz. When bands overlap, the narrowest wins. */
const CEPT: Band[] = [
  b(0.526, 1.606, msg("AM medium wave"), "broadcast"),
  b(3.5, 3.8, msg("80 m amateur radio"), "amateur"),
  b(7.0, 7.2, msg("40 m amateur radio"), "amateur"),
  b(13.553, 13.567, msg("ISM 13.56 (NFC, RFID)"), "iot"),
  b(26.957, 27.283, msg("CB radio / ISM 27"), "amateur"),
  b(50.0, 52.0, msg("6 m amateur radio"), "amateur"),
  b(87.5, 108.0, msg("FM radio"), "broadcast"),
  b(108.0, 117.975, msg("VOR / ILS aviation"), "aviation"),
  b(118.0, 137.0, msg("aviation (AM voice)"), "aviation"),
  b(137.0, 138.0, msg("weather satellites (NOAA, Meteor)"), "space"),
  b(144.0, 146.0, msg("2 m amateur radio (APRS 144.8)"), "amateur"),
  b(146.0, 156.0, msg("professional radio VHF"), "services"),
  b(156.0, 162.05, msg("marine VHF"), "services"),
  b(162.05, 174.0, msg("professional radio VHF"), "services"),
  b(169.4, 169.475, msg("wM-Bus 169 meters"), "iot"),
  b(174.0, 240.0, msg("DAB+ digital radio"), "broadcast"),
  b(380.0, 385.0, msg("TETRA emergency services (UL)"), "services"),
  b(390.0, 395.0, msg("TETRA emergency services (DL)"), "services"),
  b(400.0, 406.0, msg("weather radiosondes"), "space"),
  b(406.0, 406.1, msg("COSPAS-SARSAT beacons"), "space"),
  b(410.0, 430.0, msg("professional radio UHF"), "services"),
  b(430.0, 440.0, msg("70 cm amateur radio"), "amateur"),
  b(433.05, 434.79, msg("ISM 433 (remotes, sensors, weather stations)"), "iot"),
  b(446.0, 446.2, msg("PMR446 walkie-talkies"), "amateur"),
  b(440.0, 450.0, msg("professional radio UHF"), "services"),
  b(452.5, 457.5, msg("LTE450 utility networks (UL)"), "services"),
  b(462.5, 467.5, msg("LTE450 utility networks (DL)"), "services"),
  b(470.0, 694.0, msg("terrestrial TV DVB-T/T2"), "tv"),
  b(703.0, 733.0, msg("LTE/5G 700 (phones → tower)"), "cellular"),
  b(758.0, 788.0, msg("LTE/5G 700 (tower → phones)"), "cellular"),
  b(791.0, 821.0, msg("LTE 800 (tower → phones)"), "cellular"),
  b(832.0, 862.0, msg("LTE 800 (phones → tower)"), "cellular"),
  b(863.0, 870.0, msg("SRD 868 (LoRa, alarms, sensors, Z-Wave)"), "iot"),
  b(870.0, 876.0, msg("SRD 870–876"), "iot"),
  b(880.0, 915.0, msg("GSM/LTE 900 (phones → tower)"), "cellular"),
  b(915.0, 921.0, msg("RFID / SRD 915–921"), "iot"),
  b(921.0, 925.0, msg("GSM-R railway (DL)"), "services"),
  b(925.0, 960.0, msg("GSM/LTE 900 (tower → phones)"), "cellular"),
  b(960.0, 1215.0, msg("aviation navigation DME/TACAN"), "aviation"),
  b(1030.0, 1031.0, msg("secondary radar 1030 (interrogations)"), "aviation"),
  b(1089.0, 1091.0, msg("ADS-B / 1090 transponders"), "aviation"),
  b(1164.0, 1215.0, msg("GNSS L5/E5"), "space"),
  b(1215.0, 1300.0, msg("GNSS L2 / L-band radars"), "space"),
  b(1240.0, 1300.0, msg("23 cm amateur radio"), "amateur"),
  b(1300.0, 1400.0, msg("L-band radars"), "radar"),
  b(1427.0, 1517.0, msg("LTE L-band (1.5 GHz)"), "cellular"),
  b(1525.0, 1559.0, msg("Inmarsat (satellites)"), "space"),
  b(1559.0, 1610.0, msg("GNSS L1 (GPS, Galileo, GLONASS)"), "space"),
  b(1616.0, 1626.5, msg("Iridium (satellites)"), "space"),
  b(1710.0, 1785.0, msg("LTE 1800 (phones → tower)"), "cellular"),
  b(1805.0, 1880.0, msg("LTE 1800 (tower → phones)"), "cellular"),
  b(1880.0, 1900.0, msg("DECT cordless phones"), "iot"),
  b(1920.0, 1980.0, msg("UMTS/LTE 2100 (phones → tower)"), "cellular"),
  b(2110.0, 2170.0, msg("UMTS/LTE 2100 (tower → phones)"), "cellular"),
  b(2300.0, 2400.0, msg("TDD 2300"), "cellular"),
  b(2400.0, 2483.5, msg("Wi-Fi 2.4 GHz / Bluetooth / Zigbee"), "wifi"),
  b(2500.0, 2570.0, msg("LTE 2600 (phones → tower)"), "cellular"),
  b(2570.0, 2620.0, msg("LTE 2600 TDD"), "cellular"),
  b(2620.0, 2690.0, msg("LTE 2600 (tower → phones)"), "cellular"),
  b(2700.0, 2900.0, msg("S-band airport radars"), "radar"),
  b(2900.0, 3100.0, msg("S-band marine radars"), "radar"),
  b(3400.0, 3800.0, msg("5G 3.6 GHz (n78)"), "cellular"),
  b(5150.0, 5350.0, msg("Wi-Fi 5 GHz (channels 36–64)"), "wifi"),
  b(5470.0, 5725.0, msg("Wi-Fi 5 GHz (channels 100–140)"), "wifi"),
  b(5600.0, 5650.0, msg("C-band weather radars"), "radar"),
  b(5725.0, 5875.0, msg("SRD 5.8 GHz (Wi-Fi 149+, FPV, point-to-point)"), "iot"),
  b(5875.0, 5925.0, msg("ITS vehicles V2X"), "services"),
];

/** The USA and Canada, MHz. */
const FCC: Band[] = [
  b(0.53, 1.705, msg("AM medium wave"), "broadcast"),
  b(1.8, 2.0, msg("160 m amateur radio"), "amateur"),
  b(3.5, 4.0, msg("80 m amateur radio"), "amateur"),
  b(7.0, 7.3, msg("40 m amateur radio"), "amateur"),
  b(13.553, 13.567, msg("ISM 13.56 (NFC, RFID)"), "iot"),
  b(14.0, 14.35, msg("20 m amateur radio"), "amateur"),
  b(26.965, 27.405, msg("CB radio"), "amateur"),
  b(28.0, 29.7, msg("10 m amateur radio"), "amateur"),
  b(50.0, 54.0, msg("6 m amateur radio"), "amateur"),
  b(54.0, 72.0, msg("VHF TV (channels 2–4)"), "tv"),
  b(76.0, 88.0, msg("VHF TV (channels 5–6)"), "tv"),
  b(88.0, 108.0, msg("FM radio"), "broadcast"),
  b(108.0, 117.975, msg("VOR / ILS aviation"), "aviation"),
  b(118.0, 137.0, msg("aviation (AM voice)"), "aviation"),
  b(137.0, 138.0, msg("weather satellites"), "space"),
  b(144.0, 148.0, msg("2 m amateur radio (APRS 144.39)"), "amateur"),
  b(148.0, 174.0, msg("professional radio VHF"), "services"),
  b(156.0, 162.025, msg("marine VHF"), "services"),
  b(162.4, 162.55, msg("NOAA Weather Radio"), "broadcast"),
  b(174.0, 216.0, msg("VHF TV (channels 7–13)"), "tv"),
  b(222.0, 225.0, msg("1.25 m amateur radio"), "amateur"),
  b(225.0, 400.0, msg("military aviation (AM)"), "aviation"),
  b(314.0, 316.0, msg("remotes and sensors 315"), "iot"),
  b(400.0, 406.0, msg("weather radiosondes"), "space"),
  b(406.0, 406.1, msg("COSPAS-SARSAT beacons"), "space"),
  b(420.0, 450.0, msg("70 cm amateur radio"), "amateur"),
  b(433.05, 434.79, msg("remotes and sensors 433"), "iot"),
  b(450.0, 470.0, msg("professional radio UHF"), "services"),
  b(462.55, 467.725, msg("FRS/GMRS walkie-talkies"), "amateur"),
  b(470.0, 608.0, msg("UHF TV (channels 14–36)"), "tv"),
  b(617.0, 652.0, msg("LTE/5G 600 (tower → phones)"), "cellular"),
  b(663.0, 698.0, msg("LTE/5G 600 (phones → tower)"), "cellular"),
  b(698.0, 716.0, msg("LTE 700 (phones → tower)"), "cellular"),
  b(728.0, 746.0, msg("LTE 700 (tower → phones)"), "cellular"),
  b(746.0, 756.0, msg("LTE 700 band 13 (tower → phones)"), "cellular"),
  b(758.0, 768.0, msg("FirstNet LTE (tower → phones)"), "services"),
  b(777.0, 787.0, msg("LTE 700 band 13 (phones → tower)"), "cellular"),
  b(788.0, 798.0, msg("FirstNet LTE (phones → tower)"), "services"),
  b(806.0, 824.0, msg("public safety 800 (radios)"), "services"),
  b(824.0, 849.0, msg("cellular 850 (phones → tower)"), "cellular"),
  b(851.0, 869.0, msg("public safety 800 (repeaters)"), "services"),
  b(869.0, 894.0, msg("cellular 850 (tower → phones)"), "cellular"),
  b(902.0, 928.0, msg("ISM 915 (LoRa, meters, RFID)"), "iot"),
  b(929.0, 932.0, msg("pagers"), "services"),
  b(960.0, 1215.0, msg("aviation navigation DME/TACAN"), "aviation"),
  b(1030.0, 1031.0, msg("secondary radar 1030 (interrogations)"), "aviation"),
  b(1089.0, 1091.0, msg("ADS-B / 1090 transponders"), "aviation"),
  b(1164.0, 1215.0, msg("GNSS L5/E5"), "space"),
  b(1215.0, 1300.0, msg("GNSS L2 / L-band radars"), "space"),
  b(1240.0, 1300.0, msg("23 cm amateur radio"), "amateur"),
  b(1300.0, 1350.0, msg("L-band radars"), "radar"),
  b(1525.0, 1559.0, msg("Inmarsat (satellites)"), "space"),
  b(1559.0, 1610.0, msg("GNSS L1 (GPS, Galileo, GLONASS)"), "space"),
  b(1616.0, 1626.5, msg("Iridium (satellites)"), "space"),
  b(1710.0, 1780.0, msg("LTE AWS (phones → tower)"), "cellular"),
  b(1850.0, 1915.0, msg("PCS 1900 (phones → tower)"), "cellular"),
  b(1920.0, 1930.0, msg("DECT 6.0 cordless phones"), "iot"),
  b(1930.0, 1995.0, msg("PCS 1900 (tower → phones)"), "cellular"),
  b(2110.0, 2200.0, msg("LTE AWS (tower → phones)"), "cellular"),
  b(2305.0, 2360.0, msg("WCS 2.3 GHz"), "cellular"),
  b(2400.0, 2483.5, msg("Wi-Fi 2.4 GHz / Bluetooth / Zigbee"), "wifi"),
  b(2496.0, 2690.0, msg("LTE/5G 2.5 GHz TDD"), "cellular"),
  b(2700.0, 2900.0, msg("S-band airport radars"), "radar"),
  b(2900.0, 3100.0, msg("S-band marine radars"), "radar"),
  b(3550.0, 3700.0, msg("CBRS (LTE/5G 3.5 GHz)"), "cellular"),
  b(3700.0, 3980.0, msg("5G C-band (n77)"), "cellular"),
  b(5150.0, 5350.0, msg("Wi-Fi 5 GHz (channels 36–64)"), "wifi"),
  b(5470.0, 5730.0, msg("Wi-Fi 5 GHz (channels 100–144)"), "wifi"),
  b(5600.0, 5650.0, msg("TDWR weather radars"), "radar"),
  b(5735.0, 5850.0, msg("Wi-Fi 5 GHz (channels 149–165)"), "wifi"),
  b(5850.0, 5925.0, msg("C-V2X vehicles"), "services"),
  b(5925.0, 6000.0, msg("Wi-Fi 6 GHz"), "wifi"),
];

/** What is allocated the same way everywhere (or nearly), for regions without a plan of their own, MHz. */
const WORLD: Band[] = [
  b(0.526, 1.705, msg("AM medium wave"), "broadcast"),
  b(7.0, 7.2, msg("40 m amateur radio"), "amateur"),
  b(13.553, 13.567, msg("ISM 13.56 (NFC, RFID)"), "iot"),
  b(14.0, 14.35, msg("20 m amateur radio"), "amateur"),
  b(26.957, 27.283, msg("ISM 27 / CB radio"), "amateur"),
  b(76.0, 108.0, msg("FM radio"), "broadcast"),
  b(108.0, 117.975, msg("VOR / ILS aviation"), "aviation"),
  b(118.0, 137.0, msg("aviation (AM voice)"), "aviation"),
  b(137.0, 138.0, msg("weather satellites"), "space"),
  b(144.0, 146.0, msg("2 m amateur radio"), "amateur"),
  b(156.0, 162.05, msg("marine VHF"), "services"),
  b(400.0, 406.0, msg("weather radiosondes"), "space"),
  b(406.0, 406.1, msg("COSPAS-SARSAT beacons"), "space"),
  b(430.0, 440.0, msg("70 cm amateur radio"), "amateur"),
  b(960.0, 1215.0, msg("aviation navigation DME/TACAN"), "aviation"),
  b(1030.0, 1031.0, msg("secondary radar 1030 (interrogations)"), "aviation"),
  b(1089.0, 1091.0, msg("ADS-B / 1090 transponders"), "aviation"),
  b(1164.0, 1215.0, msg("GNSS L5/E5"), "space"),
  b(1215.0, 1300.0, msg("GNSS L2 / L-band radars"), "space"),
  b(1525.0, 1559.0, msg("Inmarsat (satellites)"), "space"),
  b(1559.0, 1610.0, msg("GNSS L1 (GPS, Galileo, GLONASS, BeiDou)"), "space"),
  b(1616.0, 1626.5, msg("Iridium (satellites)"), "space"),
  b(2400.0, 2483.5, msg("Wi-Fi 2.4 GHz / Bluetooth / Zigbee"), "wifi"),
  b(2700.0, 2900.0, msg("S-band airport radars"), "radar"),
  b(2900.0, 3100.0, msg("S-band marine radars"), "radar"),
  b(5150.0, 5350.0, msg("Wi-Fi 5 GHz (channels 36–64)"), "wifi"),
  b(5470.0, 5725.0, msg("Wi-Fi 5 GHz (channels 100–140)"), "wifi"),
  b(5725.0, 5875.0, msg("ISM 5.8 GHz (Wi-Fi 149+, FPV)"), "iot"),
];

const PLANS: Record<PlanId, Band[]> = { cept: CEPT, fcc: FCC, world: WORLD };

/** What the settings call each plan. */
export function planLabel(id: PlanId): string {
  return { cept: tr("European (CEPT)"), fcc: tr("American (FCC)"), world: tr("only bands shared worldwide") }[id];
}

/** The band plan of the active region. */
export function bands(): Band[] {
  return PLANS[region().plan];
}

const UNKNOWN: Band = b(0, 0, msg("outside the band plan"), "other");

export function bandAt(hz: number): Band {
  const mhz = hz / 1e6;
  let best: Band | null = null;
  for (const band of bands()) {
    if (band.lo <= mhz && mhz <= band.hi && (!best || band.hi - band.lo < best.hi - best.lo)) best = band;
  }
  return best ?? UNKNOWN;
}

/** "433.920 MHz", "1.842 GHz", "980 kHz" (with the language's decimal mark). */
export function formatFreq(hz: number, digits = 3): string {
  if (hz >= 1e9) return `${num(hz / 1e9, digits)} GHz`;
  if (hz >= 1e6) return `${num(hz / 1e6, digits)} MHz`;
  return `${num(hz / 1e3, 0)} kHz`;
}

export function formatWidth(hz: number): string {
  return hz >= 1e6 ? `${num(hz / 1e6, 1)} MHz` : `${num(hz / 1e3, 0)} kHz`;
}
