// APRS on the app side: the channel, and how stations and their packets read.
import { num, tr } from "./i18n.ts";
import type { AprsPacket, AprsStation, AprsWeather } from "./radio/protocol.ts";
import { aprsHz } from "./region.ts";

/** A signal on the APRS channel in use (the region's or the user's, within a channel's width). */
export const isAprs = (hz: number) => Math.abs(hz - aprsHz()) <= 12.5e3;

const KINDS: Record<AprsPacket["kind"], () => string> = {
  position: () => tr("position"),
  object: () => tr("object"),
  item: () => tr("object"),
  status: () => tr("status"),
  message: () => tr("message"),
  weather: () => tr("weather station"),
  telemetry: () => tr("telemetry"),
  other: () => tr("other packet"),
};

/** A short name for common APRS symbols ("/>" a car, "\\&" an I-gate…), from the symbol code itself, so stations
 *  saved earlier read in the current language too. */
export function symbolName(symbol: string | null | undefined): string | null {
  if (!symbol || symbol.length !== 2) return null;
  const primary = symbol[0] === "/";
  switch (symbol[1]) {
    case "#":
      return tr("digipeater");
    case "&":
      return primary ? tr("HF gateway") : tr("internet gateway (I-gate)");
    case "_":
      return tr("weather station");
    case "-":
      return tr("home");
    case ">":
      return tr("car");
    case "[":
      return primary ? tr("pedestrian") : null;
    case "b":
      return primary ? tr("bicycle") : null;
    case "<":
      return primary ? tr("motorcycle") : null;
    case "k":
      return primary ? tr("truck") : null;
    case "u":
      return primary ? tr("truck") : null;
    case "v":
      return primary ? tr("van") : null;
    case "j":
      return primary ? tr("off-road vehicle") : null;
    case "R":
      return primary ? tr("camper") : null;
    case "U":
      return primary ? tr("bus") : null;
    case "a":
      return primary ? tr("ambulance") : null;
    case "f":
      return primary ? tr("fire engine") : null;
    case "O":
      return primary ? tr("balloon") : null;
    case "'":
      return primary ? tr("light aircraft") : null;
    case "^":
      return primary ? tr("aircraft") : null;
    case "X":
      return primary ? tr("helicopter") : null;
    case "s":
      return primary ? tr("boat") : null;
    case "Y":
      return primary ? tr("yacht") : null;
    case "y":
      return primary ? tr("directional antenna") : null;
    case "l":
      return primary ? tr("laptop") : null;
    case "$":
      return primary ? tr("phone") : null;
    default:
      return null;
  }
}

/** What the station is: from its symbol when it has a common one, else from what it sends. */
export function stationWhat(s: Pick<AprsStation, "symbol" | "kind">): string {
  return symbolName(s.symbol) ?? KINDS[s.kind]();
}

export function kindLabel(k: AprsPacket["kind"]): string {
  return KINDS[k]();
}

const ALIAS = /^(WIDE|TRACE|RELAY|ECHO|GATE|TCPIP|TCPXX|qA)/;

/** How it got here: straight from the sender, or through which digipeater (the last one that passed it on). */
export function pathText(path: string[]): string {
  const done = path.filter((h) => h.endsWith("*")).map((h) => h.slice(0, -1));
  if (!done.length) return tr("direct");
  const digi = [...done].reverse().find((h) => !ALIAS.test(h));
  return digi ? tr("via {digi}", { digi }) : tr("via a digipeater");
}

const DIRS = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

export function weatherText(w: AprsWeather): string {
  const parts: string[] = [];
  if (w.temp_c !== null) parts.push(`${num(w.temp_c, 1)} °C`);
  if (w.humidity !== null) parts.push(tr("humidity {pct}%", { pct: w.humidity }));
  if (w.pressure_hpa !== null) parts.push(`${num(w.pressure_hpa)} hPa`);
  if (w.wind_kmh !== null) {
    const speed = num(w.wind_kmh);
    parts.push(
      w.wind_dir !== null && w.wind_kmh > 0
        ? tr("wind {speed} km/h from {dir}", { speed, dir: DIRS[Math.round(w.wind_dir / 45) % 8] })
        : tr("wind {speed} km/h", { speed }),
    );
    if (w.gust_kmh) parts.push(tr("gusting {gust}", { gust: num(w.gust_kmh) }));
  }
  if (w.rain_1h_mm) parts.push(tr("rain {mm} mm/h", { mm: num(w.rain_1h_mm, 1) }));
  return parts.join(", ");
}

/** One line on what a packet said. */
export function packetText(p: AprsPacket): string {
  if (p.message) return tr("to {to}: {text}", { to: p.message.to, text: p.message.text });
  if (p.weather) return weatherText(p.weather) + (p.comment ? `, ${p.comment}` : "");
  const what = p.name ? (p.killed ? tr("{name} (deleted)", { name: p.name }) : p.name) : "";
  const move = p.speed_kmh ? `${num(p.speed_kmh)} km/h` : "";
  return [what, move, p.comment].filter(Boolean).join(", ") || p.raw;
}
