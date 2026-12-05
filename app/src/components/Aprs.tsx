// APRS: the listening button, the stations on a map and as a list, and the last packets. Stations heard in earlier
// sessions stay (inventory), this session's are merged on top as they come.
import L from "leaflet";
import "leaflet/dist/leaflet.css";
import { RadioTower, Square } from "lucide-react";
import { useEffect, useRef } from "react";

import { kindLabel, packetText, pathText, stationWhat, weatherText } from "../aprs.ts";
import { formatFreq } from "../bands.ts";
import { APRS_CHANNELS, aprsHz, regionAprsHz } from "../region.ts";
import type { AprsSaved } from "../inventory.ts";
import { compass, formatDistance, offset } from "../locate.ts";
import { ago } from "../signals.ts";
import { store, useStore, type AprsSession } from "../store.ts";
import { count } from "../words.ts";
import { ATTRIBUTION, TILES } from "./AircraftMap.tsx";

const MARK = "#0e9e96";
const INK = "#18222f";

const escape = (t: string) => t.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

/** Saved stations with this session's on top, most recently heard first. */
export function aprsStations(a: AprsSession | null): AprsSaved[] {
  const by = new Map(store.inventory.aprs);
  if (a) for (const s of store.mergedAprs(a)) by.set(s.call, s);
  return [...by.values()].sort((x, y) => y.last - x.last);
}

const moving = (s: AprsSaved) => s.speed_kmh !== null && s.speed_kmh >= 3 && s.course !== null;

function shape(s: AprsSaved): string {
  if (moving(s)) {
    return `<svg viewBox="-10 -10 20 20" width="20" height="20" style="transform: rotate(${s.course}deg)" aria-hidden="true"><path d="M0 -9 L6 7 L0 3 L-6 7 Z" fill="${MARK}" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>`;
  }
  const label = s.symbol_label ?? "";
  const body = label === "digipeater" || label.startsWith("bramka")
    ? `<path d="M0 -7 L7 0 L0 7 L-7 0 Z" fill="${MARK}"/>`
    : label === "stacja pogodowa"
      ? `<rect x="-5.5" y="-5.5" width="11" height="11" rx="1.5" fill="${MARK}"/>`
      : s.kind === "object" || s.kind === "item"
        ? `<circle r="5" fill="#fff" stroke="${MARK}" stroke-width="2.5"/>`
        : `<circle r="5.5" fill="${MARK}"/>`;
  return `<svg viewBox="-10 -10 20 20" width="20" height="20" aria-hidden="true"><g stroke="#fff" stroke-width="1.5">${body}</g></svg>`;
}

export function AprsMap({ stations, home }: { stations: AprsSaved[]; home: { lat: number; lon: number } | null }) {
  const el = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layer = useRef<L.LayerGroup | null>(null);
  const fitted = useRef(0);

  useEffect(() => {
    const m = L.map(el.current!, { zoomControl: true, scrollWheelZoom: false }).setView([52, 19.4], 6);
    L.tileLayer(TILES, { maxZoom: 16, attribution: ATTRIBUTION }).addTo(m);
    layer.current = L.layerGroup().addTo(m);
    map.current = m;
    return () => {
      m.remove();
      map.current = null;
      fitted.current = 0;
    };
  }, []);

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const bounds = L.latLngBounds([]);
    const placed = stations.filter((s) => s.lat !== null && s.lon !== null && !s.killed);
    for (const s of placed) {
      if (s.trail.length > 1) L.polyline(s.trail, { color: MARK, weight: 2, opacity: 0.5, interactive: false }).addTo(g);
      if (s.ambiguity_m) L.circle([s.lat!, s.lon!], { radius: s.ambiguity_m, color: MARK, weight: 1, dashArray: "4 4", fillOpacity: 0.05, interactive: false }).addTo(g);
      const icon = L.divIcon({ className: "aprs-mark", iconSize: [20, 20], iconAnchor: [10, 10], html: `${shape(s)}<span>${escape(s.call)}</span>` });
      const what = [stationWhat(s), s.weather ? weatherText(s.weather) : "", s.comment].filter(Boolean).join(", ");
      L.marker([s.lat!, s.lon!], { icon, keyboard: false }).bindTooltip(escape(`${s.call}: ${what}`)).addTo(g);
      bounds.extend([s.lat!, s.lon!]);
    }
    if (home) {
      L.circleMarker([home.lat, home.lon], { radius: 6, color: INK, weight: 2, fillColor: "#f7f9fb", fillOpacity: 1 }).bindTooltip("Ty").addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when a new station shows up, so the user's panning and zooming stay
    if (bounds.isValid() && placed.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.2), { maxZoom: 13 });
      fitted.current = placed.length;
    }
  }, [stations, home]);

  return <div ref={el} className="aircraft-map" role="img" aria-label="Mapa stacji APRS" />;
}

function where(s: AprsSaved, home: { lat: number; lon: number } | null): string {
  if (s.lat === null || s.lon === null) return "bez pozycji";
  if (!home) return s.ambiguity_m ? `±${formatDistance(s.ambiguity_m)}` : "";
  const o = offset(home, { lat: s.lat, lon: s.lon });
  return `${formatDistance(o.m)} na ${compass(o.deg)}${s.ambiguity_m ? ` (±${formatDistance(s.ambiguity_m)})` : ""}`;
}

function facts(s: AprsSaved): string {
  const parts: string[] = [];
  if (s.weather) parts.push(weatherText(s.weather));
  if (s.speed_kmh !== null && s.speed_kmh >= 3) parts.push(`${Math.round(s.speed_kmh)} km/h na ${compass(s.course ?? 0)}`);
  if (s.altitude_m !== null) parts.push(`${Math.round(s.altitude_m)} m n.p.m.`);
  if (s.device) parts.push(s.device);
  if (s.status) parts.push(s.status);
  if (s.comment) parts.push(s.comment);
  return parts.join(", ");
}

const clock = (ms: number) => new Date(ms).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit", second: "2-digit" });

/** The APRS part of the Łączność screen. */
export function AprsSection() {
  const snap = useStore();
  const a = snap.aprs;
  const stations = aprsStations(a);
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const live = a?.live ?? false;
  const minutes = a ? Math.floor(a.seconds / 60) : 0;
  let text: string;
  if (a) {
    text = !live
      ? `Stroję na ${formatFreq(a.freqHz)}…`
      : `${count(a.packets, "pakiet", "pakiety", "pakietów")} od ${count(a.stations.length, "stacji", "stacji", "stacji")}, słucham ${minutes ? `${minutes} min` : "od chwili"}.`;
    if (live && !a.packets && a.seconds > 60) text += " Stacje nadają co kilka minut, więc chwilę to potrwa.";
  } else if (stations.length) {
    text = `${count(stations.length, "stacja", "stacje", "stacji")} APRS, ostatnia ${ago(stations[0].last)}.`;
  } else {
    text = "Pozycje i pogoda od krótkofalowców. Stacje nadają co kilka minut.";
  }
  return (
    <section className="aprs">
      <p>
        {text}{" "}
        <button className="btn" disabled={snap.radios.hackrf.status === "absent"} onClick={() => (a ? store.endAprs() : store.listenAprs())}>
          {a ? <Square className="icon" size={15} aria-hidden="true" /> : <RadioTower className="icon" size={16} aria-hidden="true" />}{" "}
          {a ? "Zakończ nasłuch" : "Nasłuchuj APRS"}
        </button>{" "}
        {!a && <AprsChannel />}
      </p>
      {stations.some((s) => s.lat !== null) && <AprsMap stations={stations} home={home} />}
      {stations.length > 0 && (
        <ul className="devices">
          {stations.map((s) => (
            <li key={s.call}>
              <div className="what">
                {s.call}
                {s.by && <span className="sub"> obiekt od {s.by}</span>}
                {s.killed && <span className="sub"> (usunięty)</span>}
              </div>
              <div className="meta">
                {[
                  // an object's line already says it is one
                  s.by ? s.symbol_label : stationWhat(s),
                  where(s, home),
                  s.direct ? "bezpośrednio" : pathText(s.path),
                  ago(s.last),
                  count(s.packets, "pakiet", "pakiety", "pakietów"),
                ]
                  .filter(Boolean)
                  .join(", ")}
              </div>
              {facts(s) && <div className="facts">{facts(s)}</div>}
            </li>
          ))}
        </ul>
      )}
      {a && a.log.length > 0 && (
        <table className="aircraft aprs-log">
          <caption>Ostatnie pakiety</caption>
          <tbody>
            {[...a.log].reverse().slice(0, 10).map((h, i) => (
              <tr key={`${h.t}-${i}`}>
                <td>{clock(a.startedAt + h.t * 1000)}</td>
                <th scope="row">{h.packet.source}</th>
                <td>{kindLabel(h.packet.kind)}</td>
                <td>{packetText(h.packet)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

/** The channel to listen on: the region's by default, another one for a border or a trip. */
function AprsChannel() {
  useStore();
  const here = regionAprsHz();
  return (
    <select className="btn" aria-label="Kanał APRS" value={aprsHz()} onChange={(e) => store.setAprsChannel(Number(e.target.value))}>
      {APRS_CHANNELS.map((hz) => (
        <option key={hz} value={hz}>
          {formatFreq(hz)}
          {hz === here ? " (tutaj)" : ""}
        </option>
      ))}
    </select>
  );
}

/** On the card of a signal on the APRS channel: start or stop decoding, and where the stations are listed. */
export function AprsCardBlock() {
  const snap = useStore();
  const a = snap.aprs;
  const n = aprsStations(a).length;
  return (
    <div className="rds aprs-card">
      <div className="ps">APRS, {formatFreq(a?.freqHz ?? aprsHz())}</div>
      <div className="meta">
        Pozycje i pogoda od krótkofalowców.{" "}
        {a?.live ? `${count(a.packets, "pakiet", "pakiety", "pakietów")} w tym nasłuchu. ` : ""}
        {n ? `${count(n, "stacja", "stacje", "stacji")} na stronie Łączność.` : "Stacje zobaczysz na stronie Łączność."}
      </div>
      <div className="listen">
        <button className="btn primary" disabled={snap.radios.hackrf.status === "absent"} onClick={() => (a ? store.endAprs() : store.listenAprs())}>
          {a ? <Square className="icon" size={15} aria-hidden="true" /> : <RadioTower className="icon" size={16} aria-hidden="true" />}{" "}
          {a ? "Zakończ nasłuch" : "Nasłuchuj APRS"}
        </button>
      </div>
    </div>
  );
}
