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
  tv: { label: "Telewizja i obraz (COFDM)", color: "#8a55d6" },
  cellular: { label: "Telefonia komórkowa", color: "#2f7de1" },
  wifi: { label: "Wi-Fi", color: "#de5fa8" },
  aviation: { label: "Lotnictwo", color: "#27456e" },
  data: { label: "Transmisja danych", color: "#4e9f3d" },
  voice: { label: "Łączność głosowa", color: "#0e9e96" },
  carrier: { label: "Nośne", color: "#6b7a90" },
  unknown: { label: "Nierozpoznane po cechach", color: "#8a94a6" },
  pending: { label: "Jeszcze nie sprawdzone", color: "#b3bcc8" },
};

const CLASS_LABELS: Record<string, string> = {
  fm_broadcast: "Radio FM",
  fm_broadcast_mono: "Prawdopodobnie radio FM (mono)",
  fm_wide: "Szeroka transmisja FM (to nie radiofonia)",
  ofdm_lte_nr: "LTE / 5G",
  lte: "LTE",
  ble: "Bluetooth LE",
  adsb: "ADS-B: transpondery samolotów",
  tetra: "TETRA: sieć radiowa służb i firm",
  dect: "DECT: baza telefonu bezprzewodowego",
  ism_device: "Urządzenie 433/868 MHz",
  gsm: "GSM: stacja bazowa 2G",
  dmr: "DMR: cyfrowa łączność radiowa",
  radiosonde: "Radiosonda meteorologiczna (RS41)",
  vdl2: "VDL2: łącze danych samolotów (ACARS)",
  vor: "VOR: radiolatarnia lotnicza",
  ils_loc: "ILS: kierunek podejścia do lądowania (localizer)",
  ofdm_wifi: "Wi-Fi",
  wifi_beacons: "Wi-Fi: punkt dostępowy (beacony)",
  wifi: "Wi-Fi: sieć",
  wifi_dsss: "Wi-Fi 802.11b (DSSS)",
  ofdm_dab: "Radio cyfrowe DAB",
  dab: "Multipleks DAB+",
  dvbt2: "Telewizja DVB-T2",
  ofdm_dvbt: "OFDM o parametrach DVB-T/T2",
  ofdm: "OFDM, nieznany standard",
  fsk_packets: "Paczki danych FSK",
  fsk_continuous: "Ciągła transmisja FSK",
  am: "AM (głos lub nadajnik AM)",
  am_voice: "Mowa w AM (np. łączność lotnicza)",
  carrier: "Niemodulowana nośna",
  narrow_constant: "Wąska modulacja kątowa (głos FM lub dane)",
  narrow_constant_bursts: "Wąskie paczki ze stałą obwiednią",
  tdma_bursts: "Paczki w stałym rytmie (TDMA)",
  unknown: "Nie wiadomo, co to",
};

export function classLabel(
  c: Classification & { lte?: LteCarrier; ble?: BleReport; adsb?: AdsbReport; tetra?: TetraCell; ism?: { devices: IsmDevice[] }; wifi?: { networks: WifiNetwork[] }; dab?: DabReport; dvbt2?: Dvbt2Report },
  rds?: RdsStation | null,
): string {
  if (c.class === "ism_device" && c.ism?.devices.length) {
    const models = [...new Set(c.ism.devices.map((d) => d.model))];
    return models.length === 1 ? models[0] : `${count(c.ism.devices.length, "urządzenie", "urządzenia", "urządzeń")} 433/868 MHz`;
  }
  if (c.class === "tetra" && c.tetra) return `TETRA: sieć ${c.tetra.mcc}/${c.tetra.mnc}`;
  if (c.class === "adsb" && c.adsb) return `ADS-B: ${count(c.adsb.aircraft.length, "samolot", "samoloty", "samolotów")}`;
  if (c.evidence.some((e) => e.key === "image_suspect")) {
    return `Obraz lustrzany: ${classLabel({ ...c, evidence: c.evidence.filter((e) => e.key !== "image_suspect") }, rds)}`;
  }
  if (c.class === "fm_broadcast" && rds?.ps.trim()) return `Radio FM: ${rds.ps.trim()}`;
  if (c.class === "ble" && c.ble) return `Bluetooth LE: ${count(c.ble.devices.length, "urządzenie", "urządzenia", "urządzeń")}`;
  if (c.class === "lte" && c.lte) {
    const plmn = c.lte.cell?.sib1?.plmns[0];
    return `LTE${plmn ? ` ${operatorName(plmn.mcc, plmn.mnc).replace(/ \(.*\)$/, "")}` : ""}${c.lte.band ? `, pasmo ${c.lte.band}` : ""}`;
  }
  if (c.class === "dvbt2" && c.dvbt2) {
    return `DVB-T2${c.dvbt2.fft ? `, FFT ${c.dvbt2.fft}` : ""}${c.dvbt2.preamble ? `, ${c.dvbt2.preamble}` : ""}`;
  }
  if (c.class === "dab" && c.dab) {
    const n = c.dab.services.filter((s) => s.label).length;
    return `DAB+: ${c.dab.ensemble ?? "multipleks"}${n ? `, ${count(n, "stacja", "stacje", "stacji")}` : ""}`;
  }
  if (c.class === "wifi" && c.wifi?.networks.length) {
    const n = c.wifi.networks.length;
    const main = mainNetwork(c.wifi.networks)!;
    return `Wi-Fi: ${ssidLabel(main)}${n > 1 ? ` i ${n - 1} ${plural(n - 1, "inna", "inne", "innych")}` : ""}`;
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

/** One line per piece of evidence; null for ones not worth showing. */
export function evidenceText(e: Evidence): string | null {
  switch (e.key) {
    case "width_hz":
      return `zajmuje ${width(e.value)}`;
    case "snr_db":
      return e.value > 3 ? `${num(e.value)} dB ponad szum` : null;
    case "duty":
      return `nadaje przez ${num(e.value * 100)}% czasu`;
    case "burst_ms":
      return e.value > 0 ? `paczki po ok. ${num(e.value, e.value < 10 ? 1 : 0)} ms` : null;
    case "period_ms":
      return `powtarzają się co ${num(e.value, e.value < 10 ? 1 : 0)} ms`;
    case "pilot_snr_db":
      return e.value > 10 ? `pilot stereo 19 kHz, ${num(e.value)} dB ponad tło` : "bez pilota stereo";
    case "deviation_khz":
      return `dewiacja FM ok. ${num(e.value)} kHz`;
    case "rds_groups":
      return `RDS odebrane (${num(e.value)} grup)`;
    case "lte_cells":
      return `potwierdzone sygnałami synchronizacji LTE (PSS i SSS): ${e.detail ? `komórki ${e.detail}` : "brak pewnych komórek"}`;
    case "lte_sib1":
      return `komórka sama się przedstawiła w SIB1: ${e.detail ?? ""}`;
    case "dvbt2_p1":
      return `${count(e.value, "symbol P1", "symbole P1", "symboli P1")} DVB-T2 (1K z przesuniętymi kopiami C i B, czego nie ma nic innego)${e.detail ? `: ${e.detail}` : ""}`;
    case "dvbt2_frame_ms":
      return `ramka T2 co ${num(e.value, 1)} ms`;
    case "dab_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} DAB po symbolu zerowym co 96 ms (moc spada w nim o ${e.detail ?? "?"} dB)`;
    case "dab_fibs":
      return `${count(e.value, "blok FIC", "bloki FIC", "bloków FIC")} z poprawną sumą kontrolną${e.detail ? ` (z ${e.detail})` : ""}: multipleks przedstawił siebie i swoje stacje`;
    case "dab_no_null":
      return "symbol trwa 1 ms jak w DAB, ale nie ma symbolu zerowego co 96 ms: to raczej zakłócenie powtarzające się co milisekundę (np. ramki USB) niż DAB";
    case "wifi_dsss":
      return `${count(e.value, "paczka", "paczki", "paczek")} 802.11b DSSS (kod Barkera, 11 chipów na bit)${e.detail ? ` w ${e.detail.replace(".", ",")} s nagrania` : ""}`;
    case "wifi_ofdm":
      return `${count(e.value, "paczka", "paczki", "paczek")} z preambułą 802.11 OFDM (krótkie i długie pola treningowe)${e.detail ? ` w ${e.detail.replace(".", ",")} s nagrania` : ""}`;
    case "wifi_networks":
      return `beacony z poprawną sumą kontrolną od ${count(e.value, "punktu dostępowego", "punktów dostępowych", "punktów dostępowych")}: sieć przedstawiła się nazwą`;
    case "wifi_beacon_ms":
      return `odzywa się co ${num(e.value, 1)} ms: tak co 100 jednostek czasu (TU) punkty dostępowe Wi-Fi rozgłaszają swoją sieć`;
    case "image_suspect":
      return `treść się zgadza, ale ta usługa nie nadaje na ${num(e.value, 1)} MHz nigdzie na świecie: najpewniej obraz lustrzany silnego sygnału w HackRF`;
    case "out_of_service_range":
      return `wygląda jak ${(CLASS_LABELS[e.detail ?? ""] ?? "znana usługa").toLowerCase()}, ale ta nie nadaje na ${num(e.value, 1)} MHz nigdzie na świecie`;
    case "am_speech":
      return `mowa: moc dźwięku zmienia się w rytmie sylab i przerw, modulacja ok. ${num(e.value * 100)}%`;
    case "am_carrier_share":
      return e.value < 0.95 ? `nośna włączana na czas mówienia (${num(e.value * 100)}% nagrania)` : "nośna przez całe nagranie";
    case "am_no_speech":
      return "w tym nagraniu bez mowy (sama nośna albo cisza)";
    case "rtl433":
      return `rtl_433 rozpoznał ${count(e.value, "wiadomość", "wiadomości", "wiadomości")}${e.detail ? `: ${e.detail}` : ""} (protokół i suma kontrolna urządzenia)`;
    case "dect_sync":
      return `${count(e.value, "pole", "pola", "pól")} synchronizacji bazy DECT${e.detail && Number(e.detail) > 0 ? `, ${e.detail} z poprawną sumą kontrolną` : ""}`;
    case "vdl2_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} VDL2 z poprawną sumą kontrolną${e.detail && e.detail !== "0" ? `, samoloty: ${e.detail}` : ""}`;
    case "sonde_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} RS41 z poprawną sumą kontrolną, numer sondy ${e.detail}`;
    case "sonde_alt":
      return `wysokość z GPS sondy ${Math.round(e.value)} m`;
    case "dmr_sync":
      return `${count(e.value, "burst", "bursty", "burstów")} DMR rozpoznanych po wzorcu synchronizacji (${(e.detail ?? "").split(",").map((x) => ({ bs: "przemiennik", ms: "radiotelefony", direct: "tryb bezpośredni" })[x] ?? x).join(", ")})`;
    case "dmr_cc":
      return `kod koloru ${e.value}`;
    case "dmr_calls":
      return `${count(e.value, "rozmowa", "rozmowy", "rozmów")} z nagłówkiem (grupa i numer radia, suma kontrolna Reeda-Solomona w porządku)`;
    case "gsm_sch":
      return `${count(e.value, "burst", "bursty", "burstów")} synchronizacji GSM z poprawną sumą kontrolną, BSIC ${e.detail}`;
    case "gsm_cell":
      return `informacje systemowe (BCCH, kod Fire w porządku): sieć ${e.detail}`;
    case "vor_radial":
      return `faza 30 Hz z AM i z podnośnej 9960 Hz: jesteś na radialu ${num(e.value)}° (kierunek magnetyczny od radiolatarni)`;
    case "ils_ddm":
      return `tony 90 i 150 Hz, różnica głębokości ${num(e.value * 100, 1)}% (${Math.abs(e.value) < 0.005 ? "na osi pasa" : e.value > 0 ? "na lewo od osi podejścia" : "na prawo od osi podejścia"})`;
    case "navaid_ident":
      return `znak ${e.detail} w Morse'ie (1020 Hz), ${count(e.value, "odczyt", "odczyty", "odczytów")}`;
    case "tetra_bsch":
      return `${count(e.value, "blok", "bloki", "bloków")} synchronizacji TETRA z poprawną sumą kontrolną${e.detail ? ` w ${e.detail.replace(".", ",")} s nagrania` : ""}`;
    case "adsb_frames":
      return `${count(e.value, "ramka", "ramki", "ramek")} Mode S z poprawną sumą kontrolną${e.detail ? ` w ${e.detail.replace(".", ",")} s nagrania` : ""}`;
    case "adsb_aircraft":
      return `${count(e.value, "samolot", "samoloty", "samolotów")} po adresach ICAO`;
    case "ble_packets":
      return `${count(e.value, "pakiet", "pakiety", "pakietów")} Bluetooth LE z poprawną sumą kontrolną${e.detail ? ` w ${e.detail.replace(".", ",")} s nagrania` : ""}`;
    case "ble_devices":
      return `${count(e.value, "adres nadawcy", "adresy nadawców", "adresów nadawców")}${e.detail ? `, po poziomie i odchyłce zegara ok. ${count(Number(e.detail), "fizyczny nadajnik", "fizyczne nadajniki", "fizycznych nadajników")}` : ""}`;
    case "ofdm_tu_us":
      return `OFDM, symbol ${num(e.value, e.value < 100 ? 1 : 0)} µs${e.detail ? `: jak ${e.detail}` : ""}`;
    case "ofdm_tg_us":
      return `odstęp ochronny ${num(e.value, 1)} µs potwierdzony rytmem symboli`;
    case "ofdm_score":
      return null;
    case "fsk_levels":
      return `${e.detail ?? `${e.value}-FSK`}: częstotliwość skacze między ${num(e.value)} poziomami`;
    case "fsk_deviation_hz":
      return `dewiacja ±${width(e.value)}`;
    case "symbol_rate":
      return `ok. ${e.value >= 1000 ? `${num(e.value / 1000, 1)} k` : num(e.value)}symboli/s`;
    case "carrier_db":
      return `wyraźna nośna w środku (${num(e.value)} dB)`;
    case "envelope_cv":
      return e.value < 0.2 ? "stała obwiednia" : e.value > 0.45 ? "mocno zmienna obwiednia" : null;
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
