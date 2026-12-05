// User-facing names for what the classifier (dsp/src/classify.rs) returns. Keys stay stable; the words live
// here, so another language is a second table, not a change in the DSP.
import { count, plural } from "./words.ts";
import type { AdsbReport, BleReport, Classification, DabReport, Dvbt2Report, Evidence, IsmDevice, LteCarrier, RdsStation, TetraCell, WifiNetwork } from "./radio/protocol.ts";
import { mainNetwork, ssidLabel } from "./wifi.ts";
import { operatorName } from "./plmn.ts";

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

export const FAMILIES: Record<Family, { label: string; color: string }> = {
  broadcast: { label: "Radio", color: "#e39a0b" },
  tv: { label: "Telewizja", color: "#8a55d6" },
  cellular: { label: "Sieci komórkowe", color: "#2f7de1" },
  wifi: { label: "Wi-Fi i Bluetooth", color: "#de5fa8" },
  aviation: { label: "Lotnictwo", color: "#27456e" },
  data: { label: "Dane i czujniki", color: "#4e9f3d" },
  voice: { label: "Łączność głosowa", color: "#0e9e96" },
  carrier: { label: "Nośne", color: "#6b7a90" },
  unknown: { label: "Nierozpoznane", color: "#8a94a6" },
  pending: { label: "Jeszcze niesprawdzone", color: "#b3bcc8" },
};

const CLASS_LABELS: Record<string, string> = {
  fm_broadcast: "Radio FM",
  fm_broadcast_mono: "Radio FM (mono)",
  fm_wide: "Szerokie FM (nie radio)",
  ofdm_lte_nr: "LTE lub 5G",
  lte: "LTE",
  ble: "Bluetooth LE",
  adsb: "Samoloty (ADS-B)",
  tetra: "Sieć TETRA",
  dect: "Baza telefonu DECT",
  ism_device: "Czujnik 433/868 MHz",
  gsm: "GSM",
  dmr: "DMR",
  radiosonde: "Radiosonda RS41",
  vdl2: "VDL2 (ACARS)",
  vor: "Radiolatarnia VOR",
  ils_loc: "ILS",
  ofdm_wifi: "Wi-Fi",
  wifi_beacons: "Punkt dostępowy Wi-Fi",
  wifi: "Wi-Fi",
  wifi_dsss: "Wi-Fi 802.11b",
  ofdm_dab: "Radio cyfrowe DAB+",
  dab: "Multipleks DAB+",
  dvbt2: "DVB-T2",
  ofdm_dvbt: "OFDM jak w DVB-T",
  ofdm: "Nieznane OFDM",
  fsk_packets: "Paczki FSK",
  fsk_continuous: "Ciągłe FSK",
  am: "AM",
  am_voice: "Głos w AM",
  carrier: "Nośna bez modulacji",
  narrow_constant: "Wąskie FM (głos lub dane)",
  narrow_constant_bursts: "Wąskie paczki (FM lub FSK)",
  tdma_bursts: "Paczki TDMA",
  unknown: "Nie wiadomo",
};

export function classLabel(
  c: Classification & { lte?: LteCarrier; ble?: BleReport; adsb?: AdsbReport; tetra?: TetraCell; ism?: { devices: IsmDevice[] }; wifi?: { networks: WifiNetwork[] }; dab?: DabReport; dvbt2?: Dvbt2Report },
  rds?: RdsStation | null,
): string {
  if (c.class === "ism_device" && c.ism?.devices.length) {
    const models = [...new Set(c.ism.devices.map((d) => d.model))];
    return models.length === 1 ? models[0] : `${count(c.ism.devices.length, "urządzenie", "urządzenia", "urządzeń")} 433/868 MHz`;
  }
  if (c.class === "tetra" && c.tetra) return `TETRA ${c.tetra.mcc}/${c.tetra.mnc}`;
  if (c.class === "adsb" && c.adsb?.aircraft.length) return `${count(c.adsb.aircraft.length, "samolot", "samoloty", "samolotów")} (ADS-B)`;
  if (c.evidence.some((e) => e.key === "image_suspect")) {
    return `${classLabel({ ...c, evidence: c.evidence.filter((e) => e.key !== "image_suspect") }, rds)} (obraz lustrzany)`;
  }
  if (c.class === "fm_broadcast" && rds?.ps.trim()) return `${rds.ps.trim()} (FM)`;
  if (c.class === "ble" && c.ble) return `Bluetooth LE, ${count(c.ble.devices.length, "urządzenie", "urządzenia", "urządzeń")}`;
  if (c.class === "lte" && c.lte) {
    const plmn = c.lte.cell?.sib1?.plmns[0];
    return `LTE${plmn ? ` ${operatorName(plmn.mcc, plmn.mnc).replace(/ \(.*\)$/, "")}` : ""}${c.lte.band ? `, pasmo ${c.lte.band}` : ""}`;
  }
  if (c.class === "dvbt2" && c.dvbt2) return `DVB-T2${c.dvbt2.fft ? `, FFT ${c.dvbt2.fft}` : ""}`;
  if (c.class === "dab" && c.dab) {
    const n = c.dab.services.filter((s) => s.label).length;
    return `${c.dab.ensemble ? `${c.dab.ensemble} (DAB+)` : "Multipleks DAB+"}${n ? `, ${count(n, "stacja", "stacje", "stacji")}` : ""}`;
  }
  if (c.class === "wifi" && c.wifi?.networks.length) {
    const n = c.wifi.networks.length;
    const main = mainNetwork(c.wifi.networks)!;
    const name = main.ssid !== null ? `Wi-Fi ${ssidLabel(main)}` : "Ukryta sieć Wi-Fi";
    return `${name}${n > 1 ? ` i ${n - 1} ${plural(n - 1, "inna", "inne", "innych")}` : ""}`;
  }
  return CLASS_LABELS[c.class] ?? c.class;
}

export function confidenceLabel(v: number): string {
  if (v >= 0.9) return "pewne";
  if (v >= 0.6) return "prawdopodobne";
  return "przypuszczenie";
}

const num = (v: number, d = 0) => v.toFixed(d).replace(".", ",");

function width(hz: number): string {
  if (hz >= 1e6) return `${num(hz / 1e6, 1)} MHz`;
  if (hz >= 10e3) return `${num(hz / 1e3)} kHz`;
  return `${num(hz / 1e3, 1)} kHz`;
}

/** " w 0,2 s" from a capture length the decoder put in the detail. */
const inSeconds = (detail?: string) => (detail ? ` w ${detail.replace(".", ",")} s` : "");

const ms = (v: number) => num(v, v < 10 ? 1 : 0);

/** One short fact per piece of evidence; null for ones not worth showing. */
export function evidenceText(e: Evidence): string | null {
  switch (e.key) {
    case "width_hz":
      return `szerokość ${width(e.value)}`;
    case "snr_db":
      return e.value > 3 ? `${num(e.value)} dB nad szumem` : null;
    case "duty":
      return `nadaje ${num(e.value * 100)}% czasu`;
    case "burst_ms":
      return e.value > 0 ? `paczki po ${ms(e.value)} ms` : null;
    case "period_ms":
      return `co ${ms(e.value)} ms`;
    case "pilot_snr_db":
      return e.value > 10 ? "pilot stereo 19 kHz" : "bez pilota stereo";
    case "deviation_khz":
      return `dewiacja ${num(e.value)} kHz`;
    case "rds_groups":
      return `RDS, ${count(e.value, "grupa", "grupy", "grup")}`;
    case "lte_cells":
      return e.detail ? `synchronizacja LTE, PCI ${e.detail}` : "synchronizacja LTE bez pewnej komórki";
    case "lte_sib1":
      return `SIB1 odczytany, ${e.detail ?? ""}`;
    case "dvbt2_p1":
      return `${count(e.value, "symbol P1", "symbole P1", "symboli P1")} DVB-T2${e.detail ? `, ${e.detail}` : ""}`;
    case "dvbt2_frame_ms":
      return `ramka T2 co ${num(e.value, 1)} ms`;
    case "dab_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} DAB co 96 ms`;
    case "dab_fibs":
      return e.detail ? `${num(e.value)} z ${e.detail} bloków FIC bez błędów` : `${count(e.value, "blok FIC", "bloki FIC", "bloków FIC")} bez błędów`;
    case "dab_no_null":
      return "rytm 1 ms bez symbolu zerowego, raczej zakłócenie niż DAB";
    case "wifi_dsss":
      return `${count(e.value, "paczka", "paczki", "paczek")} 802.11b${inSeconds(e.detail)}`;
    case "wifi_ofdm":
      return `${count(e.value, "paczka", "paczki", "paczek")} 802.11 OFDM${inSeconds(e.detail)}`;
    case "wifi_networks":
      return `beacony od ${count(e.value, "punktu dostępowego", "punktów dostępowych", "punktów dostępowych")}`;
    case "wifi_beacon_ms":
      return `beacon co ${num(e.value, 1)} ms`;
    case "image_suspect":
      return `na ${num(e.value, 1)} MHz ta usługa nie nadaje, pewnie obraz lustrzany`;
    case "out_of_service_range":
      return `wygląda jak ${(CLASS_LABELS[e.detail ?? ""] ?? "znana usługa").toLowerCase()}, ale ta nie nadaje na ${num(e.value, 1)} MHz`;
    case "am_speech":
      return `mowa, modulacja ${num(e.value * 100)}%`;
    case "am_carrier_share":
      return e.value < 0.95 ? `nośna tylko przy mówieniu (${num(e.value * 100)}% czasu)` : "nośna cały czas";
    case "am_no_speech":
      return "bez mowy w nagraniu";
    case "rtl433":
      return `rtl_433, ${count(e.value, "wiadomość", "wiadomości", "wiadomości")}${e.detail ? ` (${e.detail})` : ""}`;
    case "dect_sync":
      return `${count(e.value, "pole", "pola", "pól")} synchronizacji DECT${e.detail && Number(e.detail) > 0 ? `, ${e.detail} bez błędów` : ""}`;
    case "vdl2_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} VDL2${e.detail && e.detail !== "0" ? `, ${count(Number(e.detail), "samolot", "samoloty", "samolotów")}` : ""}`;
    case "sonde_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} RS41, sonda ${e.detail}`;
    case "sonde_alt":
      return `wysokość ${Math.round(e.value)} m`;
    case "dmr_sync":
      return `${count(e.value, "burst", "bursty", "burstów")} DMR (${(e.detail ?? "").split(",").map((x) => ({ bs: "przemiennik", ms: "radiotelefony", direct: "tryb bezpośredni" })[x] ?? x).join(", ")})`;
    case "dmr_cc":
      return `kod koloru ${e.value}`;
    case "dmr_calls":
      return `${count(e.value, "rozmowa", "rozmowy", "rozmów")} z nagłówkiem`;
    case "gsm_sch":
      return `${count(e.value, "burst", "bursty", "burstów")} synchronizacji GSM, BSIC ${e.detail}`;
    case "gsm_cell":
      return `informacje systemowe, sieć ${e.detail}`;
    case "vor_radial":
      return `radial ${num(e.value)}°`;
    case "ils_ddm":
      return `DDM ${num(e.value * 100, 1)}%, ${Math.abs(e.value) < 0.005 ? "na osi pasa" : e.value > 0 ? "na lewo od osi" : "na prawo od osi"}`;
    case "navaid_ident":
      return `znak ${e.detail} w Morse'ie, ${count(e.value, "odczyt", "odczyty", "odczytów")}`;
    case "tetra_bsch":
      return `${count(e.value, "blok", "bloki", "bloków")} synchronizacji TETRA${inSeconds(e.detail)}`;
    case "adsb_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} Mode S${inSeconds(e.detail)}`;
    case "adsb_aircraft":
      return count(e.value, "samolot", "samoloty", "samolotów");
    case "ble_packets":
      return `${count(e.value, "pakiet", "pakiety", "pakietów")} BLE${inSeconds(e.detail)}`;
    case "ble_devices":
      return `${count(e.value, "adres", "adresy", "adresów")}${e.detail ? `, ok. ${count(Number(e.detail), "nadajnik", "nadajniki", "nadajników")}` : ""}`;
    case "ofdm_tu_us":
      return `OFDM, symbol ${num(e.value, e.value < 100 ? 1 : 0)} µs${e.detail ? `, jak ${e.detail}` : ""}`;
    case "ofdm_tg_us":
      return `odstęp ochronny ${num(e.value, 1)} µs`;
    case "ofdm_score":
      return null;
    case "fsk_levels":
      return e.detail ?? `${e.value}-FSK`;
    case "fsk_deviation_hz":
      return `dewiacja ±${width(e.value)}`;
    case "symbol_rate":
      return e.value >= 1000 ? `${num(e.value / 1000, 1)} tys. symboli/s` : `${num(e.value)} symboli/s`;
    case "carrier_db":
      return `nośna w środku, ${num(e.value)} dB`;
    case "envelope_cv":
      return e.value < 0.2 ? "stała obwiednia" : e.value > 0.45 ? "zmienna obwiednia" : null;
    default:
      return null;
  }
}

/** Programme types. RDS (Europe and most of the world) and RBDS (North America) use different tables. */
const PTY_RDS = [
  "brak", "wiadomości", "publicystyka", "informacje", "sport", "edukacja", "słuchowisko", "kultura", "nauka",
  "rozmaitości", "pop", "rock", "muzyka lekka", "klasyka lekka", "klasyka poważna", "inna muzyka", "pogoda",
  "finanse", "dla dzieci", "sprawy społeczne", "religia", "telefon do studia", "podróże", "wypoczynek", "jazz",
  "country", "muzyka narodowa", "oldies", "folk", "dokument", "test alarmu", "alarm",
];
const PTY_RBDS = [
  "brak", "wiadomości", "informacje", "sport", "talk", "rock", "classic rock", "adult hits", "soft rock",
  "top 40", "country", "oldies", "soft", "nostalgia", "jazz", "klasyka", "R&B", "soft R&B", "język obcy",
  "muzyka religijna", "audycje religijne", "osobowość", "public", "college", "—", "—", "—", "—", "—", "pogoda",
  "test alarmu", "alarm",
];

export function ptyName(code: number | null, rbds: boolean): string | null {
  if (code === null) return null;
  return (rbds ? PTY_RBDS : PTY_RDS)[code] ?? null;
}
