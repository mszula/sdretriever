// Words for what rtl_433 reports. Its field names are its own (temperature_C, humidity…); the common ones get a
// translated label and a unit, the rest show as they come.
import { num, tr } from "./i18n.ts";
import type { IsmEvent } from "./radio/protocol.ts";

/** A reading with its unit, one phrase per field. */
type Fmt = (v: number | string | boolean) => string;

const n = (v: number | string | boolean, digits = 1) => num(Number(v), digits);

const FIELDS: Record<string, Fmt> = {
  temperature_C: (v) => tr("temperature {value} °C", { value: n(v) }),
  temperature_F: (v) => tr("temperature {value} °C", { value: num(((Number(v) - 32) * 5) / 9, 1) }),
  temperature_2_C: (v) => tr("temperature 2 {value} °C", { value: n(v) }),
  humidity: (v) => tr("humidity {value}%", { value: n(v, 0) }),
  pressure_hPa: (v) => tr("pressure {value} hPa", { value: n(v, 0) }),
  pressure_kPa: (v) => tr("pressure {value} kPa", { value: n(v, 0) }),
  wind_avg_m_s: (v) => tr("wind {value} m/s", { value: n(v) }),
  wind_avg_km_h: (v) => tr("wind {value} km/h", { value: n(v) }),
  wind_max_m_s: (v) => tr("gusts {value} m/s", { value: n(v) }),
  wind_max_km_h: (v) => tr("gusts {value} km/h", { value: n(v) }),
  wind_dir_deg: (v) => tr("wind direction {value}°", { value: n(v, 0) }),
  rain_mm: (v) => tr("rain total {value} mm", { value: n(v) }),
  rain_rate_mm_h: (v) => tr("rain {value} mm/h", { value: n(v) }),
  uvi: (v) => tr("UV index {value}", { value: n(v) }),
  light_lux: (v) => tr("light {value} lx", { value: n(v, 0) }),
  battery_ok: (v) => (Number(v) >= 1 ? tr("battery OK") : tr("battery low")),
  battery_V: (v) => tr("battery {value} V", { value: n(v, 2) }),
  button: (v) => tr("button {value}", { value: String(v) }),
  cmd: (v) => tr("command {value}", { value: String(v) }),
  state: (v) => tr("state {value}", { value: String(v) }),
  code: (v) => tr("code {value}", { value: String(v) }),
  power_W: (v) => tr("power {value} W", { value: n(v, 0) }),
  energy_kWh: (v) => tr("energy {value} kWh", { value: n(v, 2) }),
  moisture: (v) => tr("soil moisture {value}%", { value: n(v, 0) }),
};

/** Fields that describe the reception or the message itself, not the device. */
const META = new Set(["time", "model", "id", "channel", "mic", "mod", "freq", "freq1", "freq2", "rssi", "snr", "noise", "at_s", "protocol", "subtype"]);

/** The device's readings, one phrase each. */
export function ismFacts(ev: IsmEvent): string[] {
  const out: string[] = [];
  for (const [k, v] of Object.entries(ev)) {
    if (META.has(k) || v === null || v === undefined) continue;
    const f = FIELDS[k];
    out.push(f ? f(v) : `${k.replace(/_/g, " ")} ${String(v)}`);
  }
  return out;
}

/** "id 191, channel 2" */
export function ismIdentity(ev: IsmEvent): string {
  return [ev.id !== undefined ? `id ${ev.id}` : null, ev.channel !== undefined ? tr("channel {channel}", { channel: String(ev.channel) }) : null]
    .filter(Boolean)
    .join(", ");
}
