// APRS: the listening button, the stations on a map and as a list, and the last packets. Stations heard in earlier
// sessions stay (inventory), this session's are merged on top as they come.
import L from "leaflet";
import "leaflet/dist/leaflet.css";
import { RadioTower, Square } from "lucide-react";
import { useEffect, useRef } from "react";

import { kindLabel, packetText, pathText, stationWhat, symbolName, weatherText } from "../aprs.ts";
import { formatFreq } from "../bands.ts";
import { ago, clock, getLang, tr, trn } from "../i18n.ts";
import { APRS_CHANNELS, aprsHz, regionAprsHz } from "../region.ts";
import type { AprsSaved } from "../inventory.ts";
import { compass, formatDistance, offset } from "../locate.ts";
import { store, useStore, type AprsSession } from "../store.ts";
import { ATTRIBUTION, TILES } from "./AircraftMap.tsx";
import { ToolPanel } from "./ToolPanel.tsx";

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
  // the symbol code, not its label (which is in a language): # digipeater, & gateway, _ weather station
  const code = s.symbol?.length === 2 ? s.symbol[1] : "";
  const body = code === "#" || code === "&"
    ? `<path d="M0 -7 L7 0 L0 7 L-7 0 Z" fill="${MARK}"/>`
    : code === "_"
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
  const lang = getLang();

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
      L.circleMarker([home.lat, home.lon], { radius: 6, color: INK, weight: 2, fillColor: "#f7f9fb", fillOpacity: 1 }).bindTooltip(tr("You")).addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when a new station shows up, so the user's panning and zooming stay
    if (bounds.isValid() && placed.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.2), { maxZoom: 13 });
      fitted.current = placed.length;
    }
  }, [stations, home, lang]);

  return <div ref={el} className="aircraft-map" role="img" aria-label={tr("APRS station map")} />;
}

function where(s: AprsSaved, home: { lat: number; lon: number } | null): string {
  if (s.lat === null || s.lon === null) return tr("no position");
  if (!home) return s.ambiguity_m ? `±${formatDistance(s.ambiguity_m)}` : "";
  const o = offset(home, { lat: s.lat, lon: s.lon });
  const distance = formatDistance(o.m);
  const direction = compass(o.deg);
  return s.ambiguity_m
    ? tr("{distance} {direction} (±{accuracy})", { distance, direction, accuracy: formatDistance(s.ambiguity_m) })
    : tr("{distance} {direction}", { distance, direction });
}

function facts(s: AprsSaved): string {
  const parts: string[] = [];
  if (s.weather) parts.push(weatherText(s.weather));
  if (s.speed_kmh !== null && s.speed_kmh >= 3) parts.push(tr("heading {direction} at {speed} km/h", { direction: compass(s.course ?? 0), speed: Math.round(s.speed_kmh) }));
  if (s.altitude_m !== null) parts.push(tr("{alt} m above sea level", { alt: Math.round(s.altitude_m) }));
  if (s.device) parts.push(s.device);
  if (s.status) parts.push(s.status);
  if (s.comment) parts.push(s.comment);
  return parts.join(", ");
}

/** The APRS part of the Radio comms screen. */
export function AprsSection() {
  const snap = useStore();
  const a = snap.aprs;
  const stations = aprsStations(a);
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const live = a?.live ?? false;
  const minutes = a ? Math.floor(a.seconds / 60) : 0;
  let text: string;
  if (a) {
    const heard = a.stations.length;
    const packets = trn(a.packets, "{n} packet", "{n} packets");
    const from = trn(heard, "from {n} station", "from {n} stations");
    text = !live
      ? tr("Tuning to {freq}…", { freq: formatFreq(a.freqHz) })
      : minutes
        ? tr("{packets} {stations}, listening for {minutes} min.", { packets, stations: from, minutes })
        : tr("{packets} {stations}, just started listening.", { packets, stations: from });
    if (live && !a.packets && a.seconds > 60) text += " " + tr("Stations transmit every few minutes, so this takes a while.");
  } else if (stations.length) {
    text = trn(stations.length, "{n} APRS station, last heard {ago}.", "{n} APRS stations, last heard {ago}.", { ago: ago(stations[0].last) });
  } else {
    text = tr("Positions and weather from radio amateurs. Stations transmit every few minutes.");
  }
  return (
    <section className="aprs">
      <ToolPanel
        icon={RadioTower}
        title={tr("Radio amateurs (APRS)")}
        about={text}
        active={!!a}
        blocked={store.whyNot("aprs", aprsHz())}
        actions={
          <>
            {!a && <AprsChannel />}
            <button className={`btn${a ? "" : " primary"}`} disabled={!a && !store.canDo("aprs", aprsHz())} onClick={() => (a ? store.endAprs() : store.listenAprs())}>
              {a ? <Square className="icon" size={15} aria-hidden="true" /> : <RadioTower className="icon" size={16} aria-hidden="true" />}{" "}
              {a ? tr("End monitoring") : tr("Monitor APRS")}
            </button>
          </>
        }
      />
      {(stations.length > 0 || (a && a.log.length > 0)) && (
      <div className="summary">
      {stations.some((s) => s.lat !== null) && <AprsMap stations={stations} home={home} />}
      {stations.length > 0 && (
        <ul className="devices">
          {stations.map((s) => (
            <li key={s.call}>
              <div className="what">
                {s.call}
                {s.by && <span className="sub"> {tr("object reported by {by}", { by: s.by })}</span>}
                {s.killed && <span className="sub"> {tr("(deleted)")}</span>}
              </div>
              <div className="meta">
                {[
                  // an object's line already says it is one
                  s.by ? symbolName(s.symbol) : stationWhat(s),
                  where(s, home),
                  s.direct ? tr("direct") : pathText(s.path),
                  ago(s.last),
                  trn(s.packets, "{n} packet", "{n} packets"),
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
          <caption>{tr("Recent packets")}</caption>
          <tbody>
            {[...a.log].reverse().slice(0, 10).map((h, i) => (
              <tr key={`${h.t}-${i}`}>
                <td>{clock(a.startedAt + h.t * 1000, true)}</td>
                <th scope="row">{h.packet.source}</th>
                <td>{kindLabel(h.packet.kind)}</td>
                <td>{packetText(h.packet)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      </div>
      )}
    </section>
  );
}

/** The channel to listen on: the region's by default, another one for a border or a trip. */
function AprsChannel() {
  useStore();
  const here = regionAprsHz();
  return (
    <select className="btn" aria-label={tr("APRS channel")} value={aprsHz()} onChange={(e) => store.setAprsChannel(Number(e.target.value))}>
      {APRS_CHANNELS.map((hz) => (
        <option key={hz} value={hz}>
          {hz === here ? tr("{freq} (here)", { freq: formatFreq(hz) }) : formatFreq(hz)}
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
        {tr("Positions and weather from radio amateurs.")}{" "}
        {a?.live ? `${trn(a.packets, "{n} packet in this session.", "{n} packets in this session.")} ` : ""}
        {n ? trn(n, "{n} station on the Radio comms page.", "{n} stations on the Radio comms page.") : tr("Stations show up on the Radio comms page.")}
      </div>
      <div className="listen">
        <button className="btn primary" disabled={!a && !store.canDo("aprs", aprsHz())} title={a ? undefined : (store.whyNot("aprs", aprsHz()) ?? undefined)} onClick={() => (a ? store.endAprs() : store.listenAprs())}>
          {a ? <Square className="icon" size={15} aria-hidden="true" /> : <RadioTower className="icon" size={16} aria-hidden="true" />}{" "}
          {a ? tr("End monitoring") : tr("Monitor APRS")}
        </button>
      </div>
    </div>
  );
}
