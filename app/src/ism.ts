// Words for what rtl_433 reports. Its field names are its own (temperature_C, humidity…); the common ones get a
// Polish label and a unit, the rest show as they come.
import type { IsmEvent } from "./radio/protocol.ts";

const num = (v: number, d = 1) => v.toFixed(d).replace(".", ",");

type Field = { label: string; fmt: (v: number | string | boolean) => string };

const FIELDS: Record<string, Field> = {
  temperature_C: { label: "temperatura", fmt: (v) => `${num(Number(v))} °C` },
  temperature_F: { label: "temperatura", fmt: (v) => `${num(((Number(v) - 32) * 5) / 9)} °C` },
  temperature_2_C: { label: "temperatura 2", fmt: (v) => `${num(Number(v))} °C` },
  humidity: { label: "wilgotność", fmt: (v) => `${num(Number(v), 0)}%` },
  pressure_hPa: { label: "ciśnienie", fmt: (v) => `${num(Number(v), 0)} hPa` },
  pressure_kPa: { label: "ciśnienie", fmt: (v) => `${num(Number(v), 0)} kPa` },
  wind_avg_m_s: { label: "wiatr", fmt: (v) => `${num(Number(v))} m/s` },
  wind_avg_km_h: { label: "wiatr", fmt: (v) => `${num(Number(v))} km/h` },
  wind_max_m_s: { label: "porywy", fmt: (v) => `${num(Number(v))} m/s` },
  wind_max_km_h: { label: "porywy", fmt: (v) => `${num(Number(v))} km/h` },
  wind_dir_deg: { label: "kierunek wiatru", fmt: (v) => `${num(Number(v), 0)}°` },
  rain_mm: { label: "opad (suma)", fmt: (v) => `${num(Number(v))} mm` },
  rain_rate_mm_h: { label: "opad", fmt: (v) => `${num(Number(v))} mm/h` },
  uvi: { label: "indeks UV", fmt: (v) => num(Number(v)) },
  light_lux: { label: "światło", fmt: (v) => `${num(Number(v), 0)} lx` },
  battery_ok: { label: "bateria", fmt: (v) => (Number(v) >= 1 ? "w porządku" : "słaba") },
  battery_V: { label: "bateria", fmt: (v) => `${num(Number(v), 2)} V` },
  button: { label: "przycisk", fmt: (v) => String(v) },
  cmd: { label: "polecenie", fmt: (v) => String(v) },
  state: { label: "stan", fmt: (v) => String(v) },
  code: { label: "kod", fmt: (v) => String(v) },
  power_W: { label: "moc", fmt: (v) => `${num(Number(v), 0)} W` },
  energy_kWh: { label: "energia", fmt: (v) => `${num(Number(v), 2)} kWh` },
  moisture: { label: "wilgotność gleby", fmt: (v) => `${num(Number(v), 0)}%` },
};

/** Fields that describe the reception or the message itself, not the device. */
const META = new Set(["time", "model", "id", "channel", "mic", "mod", "freq", "freq1", "freq2", "rssi", "snr", "noise", "at_s", "protocol", "subtype"]);

/** The device's readings, one phrase each. */
export function ismFacts(ev: IsmEvent): string[] {
  const out: string[] = [];
  for (const [k, v] of Object.entries(ev)) {
    if (META.has(k) || v === null || v === undefined) continue;
    const f = FIELDS[k];
    out.push(f ? `${f.label} ${f.fmt(v)}` : `${k.replace(/_/g, " ")} ${String(v)}`);
  }
  return out;
}

/** "id 191, kanał 2" */
export function ismIdentity(ev: IsmEvent): string {
  return [ev.id !== undefined ? `id ${ev.id}` : null, ev.channel !== undefined ? `kanał ${ev.channel}` : null].filter(Boolean).join(", ");
}
