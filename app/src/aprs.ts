// APRS on the app side: the channel, and how stations and their packets read in Polish.
import type { AprsPacket, AprsStation, AprsWeather } from "./radio/protocol.ts";
import { aprsHz } from "./region.ts";

/** A signal on the APRS channel in use (the region's or the user's, within a channel's width). */
export const isAprs = (hz: number) => Math.abs(hz - aprsHz()) <= 12.5e3;

const KINDS: Record<AprsPacket["kind"], string> = {
  position: "pozycja",
  object: "obiekt",
  item: "obiekt",
  status: "status",
  message: "wiadomość",
  weather: "stacja pogodowa",
  telemetry: "telemetria",
  other: "inny pakiet",
};

/** What the station is: from its symbol when it has a common one, else from what it sends. */
export function stationWhat(s: Pick<AprsStation, "symbol_label" | "kind">): string {
  return s.symbol_label ?? KINDS[s.kind];
}

export function kindLabel(k: AprsPacket["kind"]): string {
  return KINDS[k];
}

const ALIAS = /^(WIDE|TRACE|RELAY|ECHO|GATE|TCPIP|TCPXX|qA)/;

/** How it got here: straight from the sender, or through which digipeater (the last one that passed it on). */
export function pathText(path: string[]): string {
  const done = path.filter((h) => h.endsWith("*")).map((h) => h.slice(0, -1));
  if (!done.length) return "bezpośrednio";
  const digi = [...done].reverse().find((h) => !ALIAS.test(h));
  return digi ? `przez ${digi}` : "przez digipeater";
}

const pl = (v: number, digits = 0) => v.toFixed(digits).replace(".", ",");

const DIRS = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

export function weatherText(w: AprsWeather): string {
  const parts: string[] = [];
  if (w.temp_c !== null) parts.push(`${pl(w.temp_c, 1)} °C`);
  if (w.humidity !== null) parts.push(`wilgotność ${w.humidity}%`);
  if (w.pressure_hpa !== null) parts.push(`${pl(w.pressure_hpa)} hPa`);
  if (w.wind_kmh !== null) {
    const from = w.wind_dir !== null && w.wind_kmh > 0 ? ` z ${DIRS[Math.round(w.wind_dir / 45) % 8]}` : "";
    parts.push(`wiatr ${pl(w.wind_kmh)} km/h${from}${w.gust_kmh ? `, w porywach ${pl(w.gust_kmh)}` : ""}`);
  }
  if (w.rain_1h_mm) parts.push(`deszcz ${pl(w.rain_1h_mm, 1)} mm/h`);
  return parts.join(", ");
}

/** One line on what a packet said. */
export function packetText(p: AprsPacket): string {
  if (p.message) return `do ${p.message.to}: ${p.message.text}`;
  if (p.weather) return weatherText(p.weather) + (p.comment ? `, ${p.comment}` : "");
  const what = p.name ? `${p.name}${p.killed ? " (usunięty)" : ""}` : "";
  const move = p.speed_kmh ? `${pl(p.speed_kmh)} km/h` : "";
  return [what, move, p.comment].filter(Boolean).join(", ") || p.raw;
}
