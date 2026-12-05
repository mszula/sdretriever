// Band plans for hints and for the map's allocation chart, one per kind of region (region.ts picks it): Europe
// (CEPT), the USA and Canada (FCC), and for everywhere
// else only what is the same the world over. Each band has a category for colour and grouping. Labels are
// user-facing, hence Polish.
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
export const CATEGORIES: Record<Category, { label: string; color: string }> = {
  broadcast: { label: "Radio", color: "#e39a0b" },
  tv: { label: "Telewizja", color: "#8a55d6" },
  cellular: { label: "Telefonia", color: "#2f7de1" },
  aviation: { label: "Lotnictwo", color: "#0e9e96" },
  iot: { label: "IoT i ISM", color: "#4e9f3d" },
  services: { label: "Służby i łączność", color: "#dd4b33" },
  amateur: { label: "Krótkofalowcy i PMR", color: "#c9a400" },
  space: { label: "Satelity i nawigacja", color: "#5966e8" },
  radar: { label: "Radary", color: "#c04482" },
  wifi: { label: "Wi-Fi i Bluetooth", color: "#de5fa8" },
  other: { label: "Poza planem pasm", color: "#8a94a6" },
};

export type Band = { lo: number; hi: number; label: string; category: Category };

const b = (lo: number, hi: number, label: string, category: Category): Band => ({ lo, hi, label, category });

/** Europe, MHz. When bands overlap, the narrowest wins. */
const CEPT: Band[] = [
  b(0.526, 1.606, "AM fale średnie", "broadcast"),
  b(3.5, 3.8, "80 m krótkofalowcy", "amateur"),
  b(7.0, 7.2, "40 m krótkofalowcy", "amateur"),
  b(13.553, 13.567, "ISM 13,56 (NFC, RFID)", "iot"),
  b(26.957, 27.283, "CB radio / ISM 27", "amateur"),
  b(50.0, 52.0, "6 m krótkofalowcy", "amateur"),
  b(87.5, 108.0, "radio FM", "broadcast"),
  b(108.0, 117.975, "VOR / ILS lotnictwo", "aviation"),
  b(118.0, 137.0, "lotnictwo (głos AM)", "aviation"),
  b(137.0, 138.0, "satelity meteo (NOAA, Meteor)", "space"),
  b(144.0, 146.0, "2 m krótkofalowcy (APRS 144,8)", "amateur"),
  b(146.0, 156.0, "łączność profesjonalna VHF", "services"),
  b(156.0, 162.05, "morskie VHF", "services"),
  b(162.05, 174.0, "łączność profesjonalna VHF", "services"),
  b(169.4, 169.475, "liczniki wM-Bus 169", "iot"),
  b(174.0, 240.0, "DAB+ radio cyfrowe", "broadcast"),
  b(380.0, 385.0, "TETRA służby (UL)", "services"),
  b(390.0, 395.0, "TETRA służby (DL)", "services"),
  b(400.0, 406.0, "radiosondy meteo", "space"),
  b(406.0, 406.1, "radioboje COSPAS-SARSAT", "space"),
  b(410.0, 430.0, "łączność profesjonalna UHF", "services"),
  b(430.0, 440.0, "70 cm krótkofalowcy", "amateur"),
  b(433.05, 434.79, "ISM 433 (piloty, czujniki, stacje pogody)", "iot"),
  b(446.0, 446.2, "PMR446 krótkofalówki", "amateur"),
  b(440.0, 450.0, "łączność profesjonalna UHF", "services"),
  b(452.5, 457.5, "LTE450 sieci przemysłowe (UL)", "services"),
  b(462.5, 467.5, "LTE450 sieci przemysłowe (DL)", "services"),
  b(470.0, 694.0, "telewizja naziemna DVB-T/T2", "tv"),
  b(703.0, 733.0, "LTE/5G 700 (telefony → maszt)", "cellular"),
  b(758.0, 788.0, "LTE/5G 700 (maszt → telefony)", "cellular"),
  b(791.0, 821.0, "LTE 800 (maszt → telefony)", "cellular"),
  b(832.0, 862.0, "LTE 800 (telefony → maszt)", "cellular"),
  b(863.0, 870.0, "SRD 868 (LoRa, alarmy, czujniki, Z-Wave)", "iot"),
  b(870.0, 876.0, "SRD 870–876", "iot"),
  b(880.0, 915.0, "GSM/LTE 900 (telefony → maszt)", "cellular"),
  b(915.0, 921.0, "RFID / SRD 915–921", "iot"),
  b(921.0, 925.0, "kolej GSM-R (DL)", "services"),
  b(925.0, 960.0, "GSM/LTE 900 (maszt → telefony)", "cellular"),
  b(960.0, 1215.0, "nawigacja lotnicza DME/TACAN", "aviation"),
  b(1030.0, 1031.0, "radar wtórny 1030 (zapytania)", "aviation"),
  b(1089.0, 1091.0, "ADS-B / transpondery 1090", "aviation"),
  b(1164.0, 1215.0, "GNSS L5/E5", "space"),
  b(1215.0, 1300.0, "GNSS L2 / radary L", "space"),
  b(1240.0, 1300.0, "23 cm krótkofalowcy", "amateur"),
  b(1300.0, 1400.0, "radary L", "radar"),
  b(1427.0, 1517.0, "LTE pasmo L (1,5 GHz)", "cellular"),
  b(1525.0, 1559.0, "Inmarsat (satelity)", "space"),
  b(1559.0, 1610.0, "GNSS L1 (GPS, Galileo, GLONASS)", "space"),
  b(1616.0, 1626.5, "Iridium (satelity)", "space"),
  b(1710.0, 1785.0, "LTE 1800 (telefony → maszt)", "cellular"),
  b(1805.0, 1880.0, "LTE 1800 (maszt → telefony)", "cellular"),
  b(1880.0, 1900.0, "DECT telefony bezprzewodowe", "iot"),
  b(1920.0, 1980.0, "UMTS/LTE 2100 (telefony → maszt)", "cellular"),
  b(2110.0, 2170.0, "UMTS/LTE 2100 (maszt → telefony)", "cellular"),
  b(2300.0, 2400.0, "TDD 2300", "cellular"),
  b(2400.0, 2483.5, "Wi-Fi 2,4 GHz / Bluetooth / Zigbee", "wifi"),
  b(2500.0, 2570.0, "LTE 2600 (telefony → maszt)", "cellular"),
  b(2570.0, 2620.0, "LTE 2600 TDD", "cellular"),
  b(2620.0, 2690.0, "LTE 2600 (maszt → telefony)", "cellular"),
  b(2700.0, 2900.0, "radary lotniskowe S", "radar"),
  b(2900.0, 3100.0, "radary morskie S", "radar"),
  b(3400.0, 3800.0, "5G 3,6 GHz (n78)", "cellular"),
  b(5150.0, 5350.0, "Wi-Fi 5 GHz (kanały 36–64)", "wifi"),
  b(5470.0, 5725.0, "Wi-Fi 5 GHz (kanały 100–140)", "wifi"),
  b(5600.0, 5650.0, "radary meteo C", "radar"),
  b(5725.0, 5875.0, "SRD 5,8 GHz (Wi-Fi 149+, FPV, punkty-punkt)", "iot"),
  b(5875.0, 5925.0, "ITS samochody V2X", "services"),
];

/** The USA and Canada, MHz. */
const FCC: Band[] = [
  b(0.53, 1.705, "AM fale średnie", "broadcast"),
  b(1.8, 2.0, "160 m krótkofalowcy", "amateur"),
  b(3.5, 4.0, "80 m krótkofalowcy", "amateur"),
  b(7.0, 7.3, "40 m krótkofalowcy", "amateur"),
  b(13.553, 13.567, "ISM 13,56 (NFC, RFID)", "iot"),
  b(14.0, 14.35, "20 m krótkofalowcy", "amateur"),
  b(26.965, 27.405, "CB radio", "amateur"),
  b(28.0, 29.7, "10 m krótkofalowcy", "amateur"),
  b(50.0, 54.0, "6 m krótkofalowcy", "amateur"),
  b(54.0, 72.0, "telewizja VHF (kanały 2–4)", "tv"),
  b(76.0, 88.0, "telewizja VHF (kanały 5–6)", "tv"),
  b(88.0, 108.0, "radio FM", "broadcast"),
  b(108.0, 117.975, "VOR / ILS lotnictwo", "aviation"),
  b(118.0, 137.0, "lotnictwo (głos AM)", "aviation"),
  b(137.0, 138.0, "satelity meteo", "space"),
  b(144.0, 148.0, "2 m krótkofalowcy (APRS 144,39)", "amateur"),
  b(148.0, 174.0, "łączność profesjonalna VHF", "services"),
  b(156.0, 162.025, "morskie VHF", "services"),
  b(162.4, 162.55, "NOAA Weather Radio", "broadcast"),
  b(174.0, 216.0, "telewizja VHF (kanały 7–13)", "tv"),
  b(222.0, 225.0, "1,25 m krótkofalowcy", "amateur"),
  b(225.0, 400.0, "lotnictwo wojskowe (AM)", "aviation"),
  b(314.0, 316.0, "piloty i czujniki 315", "iot"),
  b(400.0, 406.0, "radiosondy meteo", "space"),
  b(406.0, 406.1, "radioboje COSPAS-SARSAT", "space"),
  b(420.0, 450.0, "70 cm krótkofalowcy", "amateur"),
  b(433.05, 434.79, "piloty i czujniki 433", "iot"),
  b(450.0, 470.0, "łączność profesjonalna UHF", "services"),
  b(462.55, 467.725, "FRS/GMRS krótkofalówki", "amateur"),
  b(470.0, 608.0, "telewizja UHF (kanały 14–36)", "tv"),
  b(617.0, 652.0, "LTE/5G 600 (maszt → telefony)", "cellular"),
  b(663.0, 698.0, "LTE/5G 600 (telefony → maszt)", "cellular"),
  b(698.0, 716.0, "LTE 700 (telefony → maszt)", "cellular"),
  b(728.0, 746.0, "LTE 700 (maszt → telefony)", "cellular"),
  b(746.0, 756.0, "LTE 700 pasmo 13 (maszt → telefony)", "cellular"),
  b(758.0, 768.0, "FirstNet LTE (maszt → telefony)", "services"),
  b(777.0, 787.0, "LTE 700 pasmo 13 (telefony → maszt)", "cellular"),
  b(788.0, 798.0, "FirstNet LTE (telefony → maszt)", "services"),
  b(806.0, 824.0, "łączność służb 800 (radiotelefony)", "services"),
  b(824.0, 849.0, "komórki 850 (telefony → maszt)", "cellular"),
  b(851.0, 869.0, "łączność służb 800 (przemienniki)", "services"),
  b(869.0, 894.0, "komórki 850 (maszt → telefony)", "cellular"),
  b(902.0, 928.0, "ISM 915 (LoRa, liczniki, RFID)", "iot"),
  b(929.0, 932.0, "pagery", "services"),
  b(960.0, 1215.0, "nawigacja lotnicza DME/TACAN", "aviation"),
  b(1030.0, 1031.0, "radar wtórny 1030 (zapytania)", "aviation"),
  b(1089.0, 1091.0, "ADS-B / transpondery 1090", "aviation"),
  b(1164.0, 1215.0, "GNSS L5/E5", "space"),
  b(1215.0, 1300.0, "GNSS L2 / radary L", "space"),
  b(1240.0, 1300.0, "23 cm krótkofalowcy", "amateur"),
  b(1300.0, 1350.0, "radary L", "radar"),
  b(1525.0, 1559.0, "Inmarsat (satelity)", "space"),
  b(1559.0, 1610.0, "GNSS L1 (GPS, Galileo, GLONASS)", "space"),
  b(1616.0, 1626.5, "Iridium (satelity)", "space"),
  b(1710.0, 1780.0, "LTE AWS (telefony → maszt)", "cellular"),
  b(1850.0, 1915.0, "PCS 1900 (telefony → maszt)", "cellular"),
  b(1920.0, 1930.0, "DECT 6.0 telefony bezprzewodowe", "iot"),
  b(1930.0, 1995.0, "PCS 1900 (maszt → telefony)", "cellular"),
  b(2110.0, 2200.0, "LTE AWS (maszt → telefony)", "cellular"),
  b(2305.0, 2360.0, "WCS 2,3 GHz", "cellular"),
  b(2400.0, 2483.5, "Wi-Fi 2,4 GHz / Bluetooth / Zigbee", "wifi"),
  b(2496.0, 2690.0, "LTE/5G 2,5 GHz TDD", "cellular"),
  b(2700.0, 2900.0, "radary lotniskowe S", "radar"),
  b(2900.0, 3100.0, "radary morskie S", "radar"),
  b(3550.0, 3700.0, "CBRS (LTE/5G 3,5 GHz)", "cellular"),
  b(3700.0, 3980.0, "5G pasmo C (n77)", "cellular"),
  b(5150.0, 5350.0, "Wi-Fi 5 GHz (kanały 36–64)", "wifi"),
  b(5470.0, 5730.0, "Wi-Fi 5 GHz (kanały 100–144)", "wifi"),
  b(5600.0, 5650.0, "radary meteo TDWR", "radar"),
  b(5735.0, 5850.0, "Wi-Fi 5 GHz (kanały 149–165)", "wifi"),
  b(5850.0, 5925.0, "C-V2X samochody", "services"),
  b(5925.0, 6000.0, "Wi-Fi 6 GHz", "wifi"),
];

/** What is allocated the same way everywhere (or nearly), for regions without a plan of their own, MHz. */
const WORLD: Band[] = [
  b(0.526, 1.705, "AM fale średnie", "broadcast"),
  b(7.0, 7.2, "40 m krótkofalowcy", "amateur"),
  b(13.553, 13.567, "ISM 13,56 (NFC, RFID)", "iot"),
  b(14.0, 14.35, "20 m krótkofalowcy", "amateur"),
  b(26.957, 27.283, "ISM 27 / CB radio", "amateur"),
  b(76.0, 108.0, "radio FM", "broadcast"),
  b(108.0, 117.975, "VOR / ILS lotnictwo", "aviation"),
  b(118.0, 137.0, "lotnictwo (głos AM)", "aviation"),
  b(137.0, 138.0, "satelity meteo", "space"),
  b(144.0, 146.0, "2 m krótkofalowcy", "amateur"),
  b(156.0, 162.05, "morskie VHF", "services"),
  b(400.0, 406.0, "radiosondy meteo", "space"),
  b(406.0, 406.1, "radioboje COSPAS-SARSAT", "space"),
  b(430.0, 440.0, "70 cm krótkofalowcy", "amateur"),
  b(960.0, 1215.0, "nawigacja lotnicza DME/TACAN", "aviation"),
  b(1030.0, 1031.0, "radar wtórny 1030 (zapytania)", "aviation"),
  b(1089.0, 1091.0, "ADS-B / transpondery 1090", "aviation"),
  b(1164.0, 1215.0, "GNSS L5/E5", "space"),
  b(1215.0, 1300.0, "GNSS L2 / radary L", "space"),
  b(1525.0, 1559.0, "Inmarsat (satelity)", "space"),
  b(1559.0, 1610.0, "GNSS L1 (GPS, Galileo, GLONASS, BeiDou)", "space"),
  b(1616.0, 1626.5, "Iridium (satelity)", "space"),
  b(2400.0, 2483.5, "Wi-Fi 2,4 GHz / Bluetooth / Zigbee", "wifi"),
  b(2700.0, 2900.0, "radary lotniskowe S", "radar"),
  b(2900.0, 3100.0, "radary morskie S", "radar"),
  b(5150.0, 5350.0, "Wi-Fi 5 GHz (kanały 36–64)", "wifi"),
  b(5470.0, 5725.0, "Wi-Fi 5 GHz (kanały 100–140)", "wifi"),
  b(5725.0, 5875.0, "ISM 5,8 GHz (Wi-Fi 149+, FPV)", "iot"),
];

const PLANS: Record<PlanId, Band[]> = { cept: CEPT, fcc: FCC, world: WORLD };

/** What the settings call each plan. */
export const PLAN_LABELS: Record<PlanId, string> = {
  cept: "europejski (CEPT)",
  fcc: "amerykański (FCC)",
  world: "tylko pasma wspólne dla świata",
};

/** The band plan of the active region. */
export function bands(): Band[] {
  return PLANS[region().plan];
}

const UNKNOWN: Band = { lo: 0, hi: 0, label: "poza planem pasm", category: "other" };

export function bandAt(hz: number): Band {
  const mhz = hz / 1e6;
  let best: Band | null = null;
  for (const band of bands()) {
    if (band.lo <= mhz && mhz <= band.hi && (!best || band.hi - band.lo < best.hi - best.lo)) best = band;
  }
  return best ?? UNKNOWN;
}

/** "433,920 MHz", "1,842 GHz", "980 kHz". */
export function formatFreq(hz: number, digits = 3): string {
  const fmt = (v: number, d: number) => v.toFixed(d).replace(".", ",");
  if (hz >= 1e9) return `${fmt(hz / 1e9, digits)} GHz`;
  if (hz >= 1e6) return `${fmt(hz / 1e6, digits)} MHz`;
  return `${fmt(hz / 1e3, 0)} kHz`;
}

export function formatWidth(hz: number): string {
  return hz >= 1e6 ? `${(hz / 1e6).toFixed(1).replace(".", ",")} MHz` : `${Math.round(hz / 1e3)} kHz`;
}
