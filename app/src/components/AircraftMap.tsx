// Aircraft from Mode S on an OpenStreetMap background: an arrow along each one's track, its recent path and the
// listener's own position when the browser gives it.
import L from "leaflet";
import "leaflet/dist/leaflet.css";
import { useEffect, useRef } from "react";

import { getLang, tr } from "../i18n.ts";
import type { Aircraft } from "../radio/protocol.ts";

// One constant, so a self-hosted or commercial tile server is a one-line change (OSM's own servers are fine for
// personal use, not for heavy traffic).
export const TILES = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
export const ATTRIBUTION = '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a>';
const PLANE = "#27456e";

const escape = (t: string) => t.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

export function label(a: Aircraft): string {
  return a.callsign || a.icao;
}

export function AircraftMap({ aircraft, home }: { aircraft: Aircraft[]; home: { lat: number; lon: number } | null }) {
  const el = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layer = useRef<L.LayerGroup | null>(null);
  const fitted = useRef(false);
  const lang = getLang();

  useEffect(() => {
    const m = L.map(el.current!, { zoomControl: true, scrollWheelZoom: false }).setView([52, 19.4], 6);
    L.tileLayer(TILES, { maxZoom: 13, attribution: ATTRIBUTION }).addTo(m);
    layer.current = L.layerGroup().addTo(m);
    map.current = m;
    return () => {
      m.remove();
      map.current = null;
      fitted.current = false;
    };
  }, []);

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const points: L.LatLngTuple[] = [];
    if (home) {
      L.circleMarker([home.lat, home.lon], { radius: 6, color: "#18222f", weight: 2, fillColor: "#f7f9fb", fillOpacity: 1 })
        .bindTooltip(tr("You"))
        .addTo(g);
      points.push([home.lat, home.lon]);
    }
    for (const a of aircraft) {
      if (a.lat === null || a.lon === null) continue;
      if (a.trail.length > 1) {
        L.polyline(
          a.trail.map((t) => [t[0], t[1]] as L.LatLngTuple),
          { color: PLANE, weight: 2, opacity: 0.45 },
        ).addTo(g);
      }
      const turn = a.track_deg ?? 0;
      const icon = L.divIcon({
        className: "plane",
        iconSize: [22, 22],
        iconAnchor: [11, 11],
        html:
          `<svg viewBox="-11 -11 22 22" width="22" height="22" style="transform: rotate(${turn}deg)" aria-hidden="true">` +
          `<path d="M0 -10 L6 8 L0 4 L-6 8 Z" fill="${PLANE}" stroke="#fff" stroke-width="1.2" stroke-linejoin="round"/></svg>` +
          `<span>${escape(label(a))}</span>`,
      });
      L.marker([a.lat, a.lon], { icon, title: `${label(a)} (${a.icao})`, keyboard: false }).addTo(g);
      points.push([a.lat, a.lon]);
    }
    // frame the scene once, then leave panning and zooming to the user
    if (!fitted.current && points.length) {
      m.fitBounds(L.latLngBounds(points).pad(0.25), { maxZoom: 9 });
      fitted.current = true;
    }
  }, [aircraft, home, lang]);

  return <div ref={el} className="aircraft-map" role="img" aria-label={tr("Aircraft map")} />;
}
