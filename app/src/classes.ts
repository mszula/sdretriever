// User-facing names for what the classifier (dsp/src/classify.rs) returns. Keys stay stable; the words live
// here, so another language is a second table, not a change in the DSP.
import type { Classification, Evidence, RdsStation } from "./radio/protocol.ts";

export type Family = "broadcast" | "tv" | "cellular" | "wifi" | "data" | "voice" | "carrier" | "unknown" | "pending";

export const FAMILIES: Record<Family, { label: string; color: string }> = {
  broadcast: { label: "Radio", color: "#e39a0b" },
  tv: { label: "Telewizja i obraz (COFDM)", color: "#8a55d6" },
  cellular: { label: "Telefonia komórkowa", color: "#2f7de1" },
  wifi: { label: "Wi-Fi", color: "#de5fa8" },
  data: { label: "Transmisja danych", color: "#4e9f3d" },
  voice: { label: "Głos analogowy", color: "#0e9e96" },
  carrier: { label: "Nośne", color: "#6b7a90" },
  unknown: { label: "Nierozpoznane po cechach", color: "#8a94a6" },
  pending: { label: "Jeszcze nie sprawdzone", color: "#b3bcc8" },
};

const CLASS_LABELS: Record<string, string> = {
  fm_broadcast: "Radio FM",
  fm_broadcast_mono: "Prawdopodobnie radio FM (mono)",
  ofdm_lte_nr: "LTE / 5G",
  ofdm_wifi: "Wi-Fi",
  ofdm_dab: "Radio cyfrowe DAB",
  ofdm_dvbt: "OFDM o parametrach DVB-T/T2",
  ofdm: "OFDM, nieznany standard",
  fsk_packets: "Paczki danych FSK",
  fsk_continuous: "Ciągła transmisja FSK",
  am: "AM (głos lub nadajnik AM)",
  carrier: "Niemodulowana nośna",
  narrow_constant: "Wąska modulacja kątowa (głos FM lub dane)",
  narrow_constant_bursts: "Wąskie paczki ze stałą obwiednią",
  tdma_bursts: "Paczki w stałym rytmie (TDMA)",
  unknown: "Nie wiadomo, co to",
};

export function classLabel(c: Classification, rds?: RdsStation | null): string {
  if (c.class === "fm_broadcast" && rds?.ps.trim()) return `Radio FM: ${rds.ps.trim()}`;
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
