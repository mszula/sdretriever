// Weather reports in the radioteletype of weather services: from land stations (FM 12 SYNOP, after AAXX) and from ships
// (FM 13 SHIP, after BBXX), groups of five digits. The code is WMO-No. 306, read here after Wikipedia's account of it.
// Teletype has no check of any kind, so a report counts only when its groups are in the right order and make sense together.
import { regionName } from "./countries.ts";
import { msg, num, tr } from "./i18n.ts";
import { compass } from "./locate.ts";

/** Times in ms since the epoch. */
export type WeatherReport = {
  /** A land station's number, five digits, or a ship's call sign. */
  station: string;
  ship: boolean;
  /** Only ships say where they are, to a tenth of a degree. */
  lat?: number;
  lon?: number;
  /** When it was observed, to the hour, and when the report last came. */
  time: number;
  last: number;
  temp_c?: number;
  dew_c?: number;
  humidity?: number;
  /** From where; null when it kept changing. */
  wind_deg?: number | null;
  wind_ms?: number;
  /** At sea level. */
  pressure_hpa?: number;
  /** How much of the sky is covered, in eighths; 9 when it can't be seen. */
  cloud?: number;
  /** `more`: at least so much. */
  visibility_km?: number;
  visibility_more?: boolean;
  weather?: WeatherId;
};

const HOUR_MS = 3_600_000;

/** What the weather is (code table 4677, and 4680 for what automatic stations measure). */
const WEATHER = {
  haze: msg("haze"),
  mist: msg("mist"),
  fog: msg("fog"),
  dust: msg("blowing dust or sand"),
  drift: msg("blowing snow"),
  drizzle: msg("drizzle"),
  rain: msg("rain"),
  ice: msg("freezing rain"),
  sleet: msg("rain and snow"),
  snow: msg("snow"),
  showers: msg("rain showers"),
  hail: msg("hail"),
  thunder: msg("thunderstorm"),
  squalls: msg("squalls"),
  funnel: msg("waterspout or tornado"),
};
type WeatherId = keyof typeof WEATHER;

type Spans = [from: number, to: number, id: WeatherId][];
const OBSERVED: Spans = [
  [4, 5, "haze"], [6, 9, "dust"], [10, 10, "mist"], [11, 12, "fog"], [17, 17, "thunder"], [18, 18, "squalls"], [19, 19, "funnel"],
  [30, 35, "dust"], [36, 39, "drift"], [40, 49, "fog"], [50, 55, "drizzle"], [56, 57, "ice"], [58, 65, "rain"], [66, 67, "ice"],
  [68, 69, "sleet"], [70, 79, "snow"], [80, 82, "showers"], [83, 84, "sleet"], [85, 86, "snow"], [87, 90, "hail"], [91, 91, "rain"],
  [92, 92, "rain"], [93, 94, "snow"], [95, 99, "thunder"],
];
const MEASURED: Spans = [
  [4, 5, "haze"], [10, 10, "mist"], [18, 18, "squalls"], [27, 29, "drift"], [30, 35, "fog"], [50, 53, "drizzle"], [54, 56, "ice"],
  [57, 58, "rain"], [60, 63, "rain"], [64, 66, "ice"], [67, 68, "sleet"], [70, 76, "snow"], [80, 84, "showers"], [85, 87, "snow"],
  [89, 89, "hail"], [90, 96, "thunder"], [99, 99, "funnel"],
];
const weatherOf = (code: number, automatic: boolean) => (automatic ? MEASURED : OBSERVED).find(([a, b]) => code >= a && code <= b)?.[2];

/** Whose the numbers of land stations are (WMO-No. 9, Volume A), from one to the next. Not all are here: only those with no
 *  doubt about where a country's numbers begin and end. */
const COUNTRIES: [from: number, to: number, iso: string][] = [
  [1001, 1499, "NO"], [2001, 2699, "SE"], [2700, 2999, "FI"], [3001, 3199, "GB"], [3210, 3889, "GB"], [3900, 3949, "GB"], [3950, 3999, "IE"],
  [4001, 4199, "IS"], [4200, 4399, "GL"], [6020, 6199, "DK"], [6200, 6399, "NL"], [6400, 6499, "BE"], [6580, 6599, "LU"], [6600, 6799, "CH"],
  [7001, 7799, "FR"], [8001, 8494, "ES"], [8501, 8579, "PT"], [9001, 10999, "DE"], [11001, 11399, "AT"], [11400, 11799, "CZ"], [11800, 11999, "SK"],
  [12001, 12699, "PL"], [12700, 12999, "HU"], [15001, 15499, "RO"], [15500, 15799, "BG"], [16001, 16590, "IT"], [16600, 16799, "GR"],
  [17001, 17399, "TR"], [47400, 47999, "JP"], [60300, 60699, "DZ"], [60700, 60799, "TN"], [62300, 62499, "EG"], [71001, 71999, "CA"],
  [72201, 72799, "US"], [93001, 93899, "NZ"], [94100, 94989, "AU"],
];

/** The country of a land station, when its number says it. */
export function stationCountry(station: string): string | null {
  const iso = COUNTRIES.find(([a, b]) => Number(station) >= a && Number(station) <= b)?.[2];
  return iso ? regionName(iso) : null;
}

const FIVE = /^[\d/]{5}$/;
/** With more groups than this that aren't five digits nothing in a report is believed. */
const GARBLED = 1;

/** Tenths of a degree with their sign: "0123" is 12.3, "1005" −0.5. */
const tenths = (s: string): number | null => (/^[01]\d{3}$/.test(s) ? Math.round(Number(s.slice(1)) * (s[0] === "1" ? -1 : 1)) / 10 : null);

/** The hour that a report names, the last such one before it came. */
function timeOf(group: string, at: number): number | null {
  const [day, hour] = [Number(group.slice(0, 2)), Number(group.slice(2, 4))];
  if (!/^\d{4}[0134/]$/.test(group) || day < 1 || day > 31 || hour > 23) return null;
  // a station may be a little ahead of the hour
  const now = new Date(at + HOUR_MS);
  for (let back = 0; back < 3; back++) {
    const t = Date.UTC(now.getUTCFullYear(), now.getUTCMonth() - back, day, hour);
    if (new Date(t).getUTCDate() === day && t <= now.getTime()) return t;
  }
  return null;
}

/** Where a ship is: 99 and the latitude, then the quarter of the globe and the longitude. */
function placeOf(lat: string, lon: string): { lat: number; lon: number } | null {
  if (!/^99\d{3}$/.test(lat) || !/^[1357]\d{4}$/.test(lon)) return null;
  const [y, x] = [Number(lat.slice(2)) / 10, Number(lon.slice(1)) / 10];
  if (y > 90 || x > 180) return null;
  const [south, west] = [lon[0] === "3" || lon[0] === "5", lon[0] === "5" || lon[0] === "7"];
  return { lat: south ? -y : y, lon: west ? -x : x };
}

/** How far one sees (code table 4377): on a ship in ten steps. */
function visibilityOf(vv: string): Pick<WeatherReport, "visibility_km" | "visibility_more"> | null {
  if (vv === "//") return {};
  const v = Number(vv);
  if (!/^\d\d$/.test(vv) || (v > 50 && v < 56)) return null;
  if (v <= 50) return { visibility_km: v / 10 };
  if (v <= 80) return { visibility_km: v - 50 };
  if (v < 89) return { visibility_km: 5 * (v - 80) + 30 };
  if (v === 89) return { visibility_km: 70, visibility_more: true };
  const km = [0, 0.05, 0.2, 0.5, 1, 2, 4, 10, 20, 50][v - 90];
  return v === 99 ? { visibility_km: km, visibility_more: true } : { visibility_km: km };
}

/** The observations from iihVV on; null when it is not a report. */
function observed(groups: string[], unit: string): Partial<WeatherReport> | null {
  const [first, sky, ...rest] = groups;
  if (!first || !sky || !/^[0-4/][1-7/][\d/][\d/]{2}$/.test(first) || !/^[\d/](\d{4}|\/{4})$/.test(sky)) return null;
  const visibility = visibilityOf(first.slice(3));
  if (!visibility) return null;
  const out: Partial<WeatherReport> = { ...visibility };
  if (sky[0] !== "/") out.cloud = Number(sky[0]);
  if (sky[1] !== "/") {
    const [from, strong] = [Number(sky.slice(1, 3)), Number(sky.slice(3))];
    if ((from > 36 && from !== 99) || (from === 0 && strong > 0)) return null;
    let speed = strong;
    // a hundred or more has a group of its own
    if (strong === 99 && /^00\d{3}$/.test(rest[0] ?? "")) speed = Number(rest.shift()!.slice(2));
    if (unit !== "/") {
      out.wind_deg = from === 99 ? null : from * 10;
      out.wind_ms = unit === "0" || unit === "1" ? speed : Math.round(speed * 5.14444) / 10;
      if (out.wind_ms > 100) return null;
    }
  }
  let before = 0;
  let garbled = 0;
  for (const g of rest) {
    if (/^(222[\d/]{2}|333|444|555)$/.test(g)) break;
    if (!FIVE.test(g) || g[0] === "/" || g[0] === "0") {
      if (++garbled > GARBLED) return null;
      continue;
    }
    const kind = Number(g[0]);
    if (kind <= before) return null;
    before = kind;
    const value = g.slice(1);
    if (value === "////") continue;
    if (kind === 1) {
      const t = tenths(value);
      if (t === null || t < -80 || t > 60) return null;
      out.temp_c = t;
    } else if (kind === 2) {
      const t = tenths(value);
      if (value[0] === "9" && Number(value.slice(1)) <= 100) out.humidity = Number(value.slice(1));
      else if (t === null || t < -90 || t > 40) return null;
      else out.dew_c = t;
    } else if (kind === 4 && /^[09]\d{4}$/.test(`${value}0`)) {
      // a station in the mountains gives the height of a pressure instead, which begins with another digit
      const p = Number(value) / 10 + (value[0] === "0" ? 1000 : 0);
      if (p > 1090) return null;
      out.pressure_hpa = p;
    } else if (kind === 7 && /^\d\d/.test(value)) {
      const weather = weatherOf(Number(value.slice(0, 2)), first[1] === "7");
      if (weather) out.weather = weather;
    }
  }
  // the air can't hold more water than that
  if (out.temp_c !== undefined && out.dew_c !== undefined && out.dew_c > out.temp_c + 0.5) return null;
  return [out.temp_c, out.pressure_hpa, out.wind_ms].some((v) => v !== undefined) ? out : null;
}

/** The reports in a text that came at `at`. */
export function reportsIn(text: string, at: number): WeatherReport[] {
  const out: WeatherReport[] = [];
  let form: "land" | "ship" | null = null;
  let hour = "";
  // each ends with =; the last one isn't whole while more may come
  const parts = text.replace(/NNNN/g, "=\0=").split("=");
  for (const part of parts.slice(0, -1)) {
    if (part === "\0") {
      form = null;
      continue;
    }
    let words = part.split(/\s+/).filter(Boolean);
    const head = Math.max(words.lastIndexOf("AAXX"), words.lastIndexOf("BBXX"));
    if (head >= 0) {
      form = words[head] === "AAXX" ? "land" : "ship";
      words = words.slice(head + 1);
      if (form === "land") hour = words.shift() ?? "";
    }
    if (!form) continue;
    const ship = form === "ship";
    const [station, ...groups] = words;
    if (!station || !(ship ? /^[A-Z\d]{3,9}$/ : /^\d{5}$/).test(station)) continue;
    const said = ship ? (groups.shift() ?? "") : hour;
    const time = timeOf(said, at);
    const place = ship ? placeOf(groups.shift() ?? "", groups.shift() ?? "") : {};
    const seen = place && observed(groups, said[4]);
    if (time === null || !seen || Number(station) < 1000) continue;
    out.push({ station, ship, ...place, time, last: at, ...seen });
  }
  return out;
}

const KEEP = 1000;
/** Ships that keep their names to themselves are all called this. */
const NAMELESS = /^(SHIP|MASKST\w*)$/;
/** What tells one from another. */
export const keyOf = (r: WeatherReport): string => (NAMELESS.test(r.station) ? `${r.station} ${r.lat} ${r.lon}` : r.station);

/** Two lists as one, the latest report of each station, the latest first. One that came twice has what either had. */
export function joinWeather(old: WeatherReport[], now: WeatherReport[]): WeatherReport[] {
  const all = new Map(old.map((r) => [keyOf(r), r]));
  for (const r of now) {
    const have = all.get(keyOf(r));
    if (!have || r.time > have.time) all.set(keyOf(r), r);
    else if (r.time === have.time) all.set(keyOf(r), r.last > have.last ? { ...have, ...r } : { ...r, ...have });
  }
  return [...all.values()].sort((a, b) => b.time - a.time || a.station.localeCompare(b.station)).slice(0, KEEP);
}

/** Adds the reports in a text that came at `at`; the list as it was when there are none. */
export function addWeather<T extends WeatherReport[] | undefined>(old: T, text: string, at: number): WeatherReport[] | T {
  const now = reportsIn(text, at);
  return now.length ? joinWeather(old ?? [], now) : old;
}

/** How much of the sky is covered. */
function skyText(cloud: number): string {
  if (cloud === 0) return tr("clear sky");
  return cloud === 9 ? tr("sky not visible") : tr("clouds {n}/8", { n: cloud });
}

/** What a report says, the weather first. */
export function reportText(r: WeatherReport): string {
  const wind = r.wind_ms === undefined ? null : num(r.wind_ms, r.wind_ms % 1 ? 1 : 0);
  const km = r.visibility_km === undefined ? null : num(r.visibility_km, r.visibility_km < 5 && r.visibility_km % 1 ? 1 : 0);
  return [
    r.temp_c !== undefined && `${num(r.temp_c, 1)} °C`,
    r.weather && Object.hasOwn(WEATHER, r.weather) && tr(WEATHER[r.weather]),
    r.cloud !== undefined && skyText(r.cloud),
    wind !== null && (r.wind_deg && r.wind_ms ? tr("wind {speed} m/s from {dir}", { speed: wind, dir: compass(r.wind_deg) }) : tr("wind {value} m/s", { value: wind })),
    r.pressure_hpa !== undefined && `${num(r.pressure_hpa, 1)} hPa`,
    r.dew_c !== undefined && tr("dew point {value} °C", { value: num(r.dew_c, 1) }),
    r.humidity !== undefined && tr("humidity {value}%", { value: num(r.humidity) }),
    km !== null && (r.visibility_more ? tr("visibility over {km} km", { km }) : tr("visibility {km} km", { km })),
  ]
    .filter(Boolean)
    .join(", ");
}
