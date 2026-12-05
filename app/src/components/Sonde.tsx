// Radiosondes: following one on its frequency, its path on a map with the landing guess, and the facts.
import L from "leaflet";
import "leaflet/dist/leaflet.css";
import { Square, Wind } from "lucide-react";
import { useEffect, useRef } from "react";

import { ago, getLang, num, tr, trn } from "../i18n.ts";
import { compass, formatDistance, offset } from "../locate.ts";
import type { Sonde } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";
import { ATTRIBUTION, TILES } from "./AircraftMap.tsx";
import { TX_MARK } from "./PlacesMap.tsx";

const PATH = "#27456e";
const INK = "#18222f";

/** Radiosondes fly on 400–406 MHz (meteorological aids). */
export const sondeRange = (hz: number) => hz >= 400e6 && hz <= 406.1e6;

export function SondeMap({ sonde, home }: { sonde: Sonde; home: { lat: number; lon: number } | null }) {
  const el = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layer = useRef<L.LayerGroup | null>(null);
  const fitted = useRef(0);
  const lang = getLang();

  useEffect(() => {
    const m = L.map(el.current!, { zoomControl: true, scrollWheelZoom: false }).setView([52, 19.4], 6);
    L.tileLayer(TILES, { maxZoom: 14, attribution: ATTRIBUTION }).addTo(m);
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
    const pts: L.LatLngTuple[] = sonde.trail.map((p) => [p[0], p[1]]);
    const f = sonde.last;
    if (f.lat !== null && f.lon !== null) pts.push([f.lat, f.lon]);
    if (pts.length > 1) L.polyline(pts, { color: PATH, weight: 2.5, opacity: 0.7 }).addTo(g);
    if (f.lat !== null && f.lon !== null) {
      L.circleMarker([f.lat, f.lon], { radius: 7, color: "#fff", weight: 2, fillColor: PATH, fillOpacity: 1 })
        .bindTooltip(`${sonde.serial}${f.alt_m !== null ? `, ${Math.round(f.alt_m)} m` : ""}`, { permanent: true, direction: "right", offset: [8, 0] })
        .addTo(g);
    }
    if (sonde.landing) {
      const icon = L.divIcon({ className: "tx-mark", iconSize: [24, 24], iconAnchor: [12, 12], html: TX_MARK });
      L.marker(sonde.landing, { icon, keyboard: false }).bindTooltip(tr("Approximate landing spot")).addTo(g);
      L.polyline([pts.at(-1) ?? sonde.landing, sonde.landing], { color: INK, weight: 1.5, dashArray: "6 5", interactive: false }).addTo(g);
      pts.push(sonde.landing);
    }
    if (home) {
      L.circleMarker([home.lat, home.lon], { radius: 6, color: INK, weight: 2, fillColor: "#f7f9fb", fillOpacity: 1 }).bindTooltip(tr("You")).addTo(g);
      pts.push([home.lat, home.lon]);
    }
    // frame the scene when it first has a path, then again only if it has grown a lot
    if (pts.length && (fitted.current === 0 || pts.length > fitted.current * 2)) {
      m.fitBounds(L.latLngBounds(pts).pad(0.25), { maxZoom: 12 });
      fitted.current = pts.length;
    }
  }, [sonde, home, lang]);

  return <div ref={el} className="aircraft-map" role="img" aria-label={tr("Radiosonde flight map")} />;
}

export function sondeFacts(s: Sonde, home: { lat: number; lon: number } | null): string[] {
  const f = s.last;
  const out: string[] = [];
  if (f.alt_m !== null) out.push(tr("{alt} km, peak {max} km", { alt: num(f.alt_m / 1000, 1), max: num(s.max_alt_m / 1000, 1) }));
  if (f.climb_ms !== null) {
    const rate = num(Math.abs(f.climb_ms), 1);
    out.push(
      f.climb_ms >= 0
        ? tr("climbing {rate} m/s", { rate })
        : s.max_alt_m - (f.alt_m ?? 0) > 500
          ? tr("descending {rate} m/s, balloon burst", { rate })
          : tr("descending {rate} m/s", { rate }),
    );
  }
  if (f.speed_kmh !== null && f.heading !== null) out.push(tr("drifting {direction} at {speed} km/h", { direction: compass(f.heading), speed: num(f.speed_kmh) }));
  if (home && f.lat !== null && f.lon !== null) {
    const o = offset(home, { lat: f.lat, lon: f.lon });
    out.push(tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }));
  }
  if (f.satellites !== null) out.push(trn(f.satellites, "{n} GPS satellite", "{n} GPS satellites"));
  return out;
}

/** On a card of a signal on 400–406 MHz: what the sonde says, and following it. */
export function SondeBlock({ freq, emitterId, saved, canFollow }: { freq: number; emitterId?: number; saved: (Sonde & { at: number }) | null; canFollow: boolean }) {
  const snap = useStore();
  const so = snap.sonde && Math.abs(snap.sonde.freqHz - freq) < 10e3 ? snap.sonde : null;
  const s = so?.sondes.at(-1) ?? saved;
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  return (
    <div className="rds sonde" aria-live="off">
      <div className="ps">{s ? tr("Radiosonde {serial}", { serial: s.serial }) : so ? tr("Sonde tracking") : tr("Maybe a radiosonde")}</div>
      <div className="meta">
        {so
          ? so.live
            ? s
              ? trn(so.frames, "{n} frame in {seconds} s. Scan paused.", "{n} frames in {seconds} s. Scan paused.", { seconds: Math.round(so.seconds) })
              : tr("Waiting {seconds} s for a frame.", { seconds: Math.round(so.seconds) })
            : tr("Tuning…")
          : s
            ? tr("Last heard {ago}.", { ago: ago(saved?.at ?? Date.now()) })
            : tr("Weather balloons launch around 11 and 23 UTC. Tracking shows position and altitude.")}
      </div>
      {s && <div className="facts">{sondeFacts(s, home).join(", ")}</div>}
      {s?.landing && (
        <div className="facts">
          {home
            ? tr("Will land about {distance} from you (estimate).", { distance: formatDistance(offset(home, { lat: s.landing[0], lon: s.landing[1] }).m) })
            : tr("Will land roughly at the marked spot.")}
        </div>
      )}
      {s && (s.last.lat !== null || s.trail.length > 0) && <SondeMap sonde={s} home={home} />}
      {(so || canFollow) && (
        <div className="listen">
          {so ? (
            <button className="btn primary" onClick={() => store.endSonde()}>
              <Square className="icon" size={15} aria-hidden="true" /> {tr("Stop tracking")}
            </button>
          ) : (
            <button className="btn" onClick={() => store.followSonde(freq, emitterId)}>
              <Wind className="icon" size={16} aria-hidden="true" /> {tr("Track the sonde")}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
