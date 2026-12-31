// Mobile networks by country and network code (MCC-MNC), as GSM's System Information and LTE's SIB1 name them.
// The big networks of some countries; any other shows as its codes and country.
import { country } from "./countries.ts";
import { tr } from "./i18n.ts";

const OPERATORS: Record<string, string> = {
  "262-01": "Telekom", "262-02": "Vodafone", "262-03": "O2",
  "230-01": "T-Mobile", "230-02": "O2", "230-03": "Vodafone",
  "231-01": "Orange", "231-02": "Telekom", "231-06": "O2",
  "232-01": "A1", "232-03": "Magenta", "232-05": "Drei", "232-10": "Drei",
  "234-10": "O2", "234-15": "Vodafone", "234-20": "Three", "234-30": "EE", "234-33": "EE",
  "208-01": "Orange", "208-10": "SFR", "208-15": "Free", "208-20": "Bouygues Telecom",
  "222-01": "TIM", "222-10": "Vodafone", "222-50": "Iliad", "222-88": "WindTre",
  "214-01": "Vodafone", "214-03": "Orange", "214-04": "Yoigo", "214-07": "Movistar",
  "204-04": "Vodafone", "204-08": "KPN", "204-16": "Odido", "204-20": "Odido",
  "255-01": "Vodafone", "255-03": "Kyivstar", "255-06": "lifecell",
  "246-01": "Telia", "246-02": "Bitė", "246-03": "Tele2",
  "240-01": "Telia", "240-02": "Tre", "240-07": "Tele2", "240-08": "Telenor",
  "242-01": "Telenor", "242-02": "Telia",
  "238-01": "TDC", "238-02": "Telenor", "238-06": "3", "238-20": "Telia",
  "310-120": "T-Mobile", "310-260": "T-Mobile", "310-410": "AT&T", "311-480": "Verizon",
  "302-220": "Telus", "302-610": "Bell", "302-720": "Rogers",
  "505-01": "Telstra", "505-02": "Optus", "505-03": "Vodafone",
  "440-10": "NTT docomo", "440-11": "Rakuten", "440-20": "SoftBank", "440-50": "au", "440-51": "au",
  "260-01": "Plus",
  "260-02": "T-Mobile",
  "260-03": "Orange",
  "260-06": "Play",
  "260-15": "Aero2",
  "260-16": "Aero2",
  "260-17": "Aero2",
  // the railways' own networks (GSM-R)
  "202-04": "OSE", "204-21": "ProRail", "206-02": "Infrabel", "208-14": "SNCF Réseau", "214-51": "Adif", "216-99": "MÁV",
  "220-21": "Infrastruktura železnice Srbije", "222-30": "RFI", "226-19": "CFR", "228-06": "SBB", "230-98": "Správa železnic",
  "231-99": "ŽSR", "232-91": "ÖBB", "234-12": "Network Rail", "234-13": "Network Rail", "235-95": "Network Rail",
  "238-23": "Banedanmark", "240-21": "Trafikverket", "242-20": "Bane NOR", "242-21": "Bane NOR", "244-17": "Finnish Transport Agency",
  "246-05": "LTG Infra", "260-35": "PKP PLK", "262-10": "DB InfraGO", "262-60": "DB InfraGO", "268-12": "Infraestruturas de Portugal",
  "270-71": "CFL", "284-07": "NRIC", "293-10": "SŽ-Infrastruktura",
  get "260-34"() { return tr("NetWorkS! (shared T-Mobile and Orange network)"); },
};

/** "Orange (260-03)", or the country and codes for a network not in the table. */
export function operatorName(mcc: string, mnc: string): string {
  const name = OPERATORS[`${mcc}-${mnc}`];
  return name ? `${name} (${mcc}-${mnc})` : tr("network {mcc}-{mnc}, {country}", { mcc, mnc, country: country(Number(mcc)) });
}

/** GSM's channels 940–974, 918.2–925 MHz, are the railways' (3GPP TS 45.005, "R-GSM 900" and "ER-GSM 900"): a cell
 *  read there is GSM-R whatever the country. */
export const gsmName = (hz: number): string => (hz >= 918.1e6 && hz <= 925.1e6 ? "GSM-R" : "GSM");

/** Downlink frequency of a GSM channel (ARFCN) in the 900 (railways' included) and 1800 MHz bands. */
export function arfcnHz(n: number): number | null {
  if (n >= 1 && n <= 124) return 935.2e6 + 0.2e6 * (n - 1);
  if (n === 0) return 935e6;
  if (n >= 940 && n <= 974) return 918.2e6 + 0.2e6 * (n - 940);
  if (n >= 975 && n <= 1023) return 925.2e6 + 0.2e6 * (n - 975);
  if (n >= 512 && n <= 885) return 1805.2e6 + 0.2e6 * (n - 512);
  return null;
}

/** The GSM channel of a frequency on the 200 kHz raster (900 and 1800 MHz, the railways' channels included). */
export function arfcnOf(hz: number): number | null {
  for (const n of [...Array(125).keys(), ...Array.from({ length: 84 }, (_, i) => 940 + i), ...Array.from({ length: 374 }, (_, i) => 512 + i)]) {
    const f = arfcnHz(n);
    if (f !== null && Math.abs(f - hz) < 60e3) return n;
  }
  return null;
}

/** Channel width of an LTE carrier from the resource blocks in its MIB, MHz. */
export function lteWidthMhz(nRb: number): number {
  return ({ 6: 1.4, 15: 3, 25: 5, 50: 10, 75: 15, 100: 20 } as Record<number, number>)[nRb] ?? nRb * 0.2;
}

/** What a cell's scheduled SIBs broadcast (LTE, EN 36.331): the open capabilities worth naming — emergency
 *  warnings above all (ETWS SIB10/11, CMAS SIB12), the neighbour lists and the time — with the rest left as their
 *  numbers. The SIBs are known from SIB1's schedule; of their contents only the warnings are read (lte_warnings.rs). */
export function sibInfoLte(sibs: number[]): string[] {
  const has = (n: number) => sibs.includes(n);
  const out: string[] = [];
  if (has(4) || has(5)) out.push(tr("neighbour cells"));
  else if (has(3)) out.push(tr("cell reselection"));
  if (has(6) || has(7) || has(8)) out.push(tr("neighbours on other networks"));
  if (has(10) || has(11) || has(12)) out.push(tr("emergency warnings"));
  if (has(16)) out.push(tr("time of day"));
  const named = new Set([2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 16]);
  const rest = sibs.filter((n) => !named.has(n));
  if (rest.length) out.push(`SIB ${rest.join(", ")}`);
  return out;
}
