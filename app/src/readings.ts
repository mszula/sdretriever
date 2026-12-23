// What a sensor or a meter measured, in words: the names are rtl_433's (temperature_C, humidity...), and our own
// decoders use the same ones (dsp/src/reading.rs).
import { num, tr } from "./i18n.ts";

export type Reading = { what: string; value: number };

type Value = number | string | boolean;
/** One phrase a reading, or null where there is nothing to say (no smoke, no leak). */
type Fmt = (v: Value) => string | null;

const n = (v: Value, digits = 1) => num(Number(v), digits);
const on = (v: Value) => Number(v) >= 1;

const FIELDS: Record<string, Fmt> = {
  temperature_C: (v) => tr("temperature {value} °C", { value: n(v) }),
  temperature_F: (v) => tr("temperature {value} °C", { value: num(((Number(v) - 32) * 5) / 9, 1) }),
  temperature_2_C: (v) => tr("temperature 2 {value} °C", { value: n(v) }),
  target_temperature_C: (v) => tr("set to {value} °C", { value: n(v) }),
  supply_temperature_C: (v) => tr("supply {value} °C", { value: n(v) }),
  return_temperature_C: (v) => tr("return {value} °C", { value: n(v) }),
  dewpoint_C: (v) => tr("dew point {value} °C", { value: n(v) }),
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
  moisture: (v) => tr("soil moisture {value}%", { value: n(v, 0) }),
  conductivity_uS_cm: (v) => tr("soil conductivity {value} µS/cm", { value: n(v, 0) }),
  co2_ppm: (v) => `CO₂ ${n(v, 0)} ppm`,
  tvoc_ug_m3: (v) => `TVOC ${n(v, 0)} µg/m³`,
  pm2_5_ug_m3: (v) => `PM2.5 ${n(v, 0)} µg/m³`,
  pm10_ug_m3: (v) => `PM10 ${n(v, 0)} µg/m³`,
  formaldehyde_mg_m3: (v) => tr("formaldehyde {value} mg/m³", { value: n(v, 2) }),
  mass_kg: (v) => tr("weight {value} kg", { value: n(v, 2) }),
  distance_m: (v) => tr("distance {value} m", { value: n(v, 2) }),
  count: (v) => tr("count {value}", { value: n(v, 0) }),
  battery: (v) => tr("battery {value}%", { value: n(v, 0) }),
  battery_ok: (v) => (on(v) ? tr("battery OK") : tr("battery low")),
  battery_low: (v) => (on(v) ? tr("battery low") : tr("battery OK")),
  battery_V: (v) => tr("battery {value} V", { value: n(v, 2) }),
  button: (v) => tr("button {value}", { value: String(v) }),
  cmd: (v) => tr("command {value}", { value: String(v) }),
  state: (v) => tr("state {value}", { value: String(v) }),
  code: (v) => tr("code {value}", { value: String(v) }),
  voltage_V: (v) => tr("voltage {value} V", { value: n(v) }),
  current_A: (v) => tr("current {value} A", { value: n(v, 2) }),
  power_W: (v) => tr("power {value} W", { value: n(v, 0) }),
  energy_kWh: (v) => tr("energy {value} kWh", { value: n(v, 2) }),
  energy_GJ: (v) => tr("energy {value} GJ", { value: n(v, 3) }),
  volume_m3: (v) => tr("volume {value} m³", { value: n(v, 3) }),
  volume_l: (v) => tr("volume {value} l", { value: n(v) }),
  gas_m3: (v) => tr("gas {value} m³", { value: n(v, 3) }),
  water_l: (v) => tr("water {value} l", { value: n(v, 0) }),
  flow_m3_h: (v) => tr("flow {value} m³/h", { value: n(v, 3) }),
  heat_units: (v) => tr("{value} heat units", { value: n(v, 0) }),
  on: (v) => (on(v) ? tr("on") : tr("off")),
  level: (v) => tr("level {value}%", { value: n(v, 0) }),
  open: (v) => (on(v) ? tr("is open") : tr("is closed")),
  unlocked: (v) => (on(v) ? tr("unlocked") : tr("locked")),
  motion: (v) => (on(v) ? tr("motion") : tr("no motion")),
  smoke: (v) => (on(v) ? tr("SMOKE") : null),
  co_alarm: (v) => (on(v) ? tr("CARBON MONOXIDE") : null),
  gas_alarm: (v) => (on(v) ? tr("GAS") : null),
  leak: (v) => (on(v) ? tr("water leak") : null),
  tamper: (v) => (on(v) ? tr("opened or moved") : null),
  problem: (v) => (on(v) ? tr("fault") : null),
};

/** A name we have no words for shows as it came. */
export function readingText(what: string, value: Value): string | null {
  const f = FIELDS[what];
  return f ? f(value) : `${what.replace(/_/g, " ")} ${String(value)}`;
}

/** Readings that tell whether somebody is at home, or what they use: shown in the local build, or for one's own. */
const AT_HOME = new Set([
  "on", "level", "open", "unlocked", "motion", "target_temperature_C", "power_W", "current_A", "energy_kWh", "energy_GJ", "volume_m3", "volume_l",
  "gas_m3", "water_l", "flow_m3_h",
]);
export const tellsOfHome = (what: string): boolean => AT_HOME.has(what);

/** The words of a list of readings. */
export const readingsText = (list: Reading[]): string[] => list.map((r) => readingText(r.what, r.value)).filter((s): s is string => !!s);
