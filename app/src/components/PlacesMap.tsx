// Where a signal was heard, on an OpenStreetMap background: a dot per place, darker where it was stronger, and the
// transmitter's estimated whereabouts (a dashed circle) or, when it lies beyond the places, an arrow its way.
import L from "leaflet";
import "leaflet/dist/leaflet.css";
import { useEffect, useRef } from "react";

import { ago, getLang, tr } from "../i18n.ts";
import type { Sighting } from "../inventory.ts";
import type { Located } from "../locate.ts";
import { ATTRIBUTION, TILES } from "./AircraftMap.tsx";

/** One blue, light to dark (sequential): steps 250-700, light enough to read as weak, dark enough to see on tiles. */
export const STRENGTH = ["#86b6ef", "#6da7ec", "#5598e7", "#3987e5", "#2a78d6", "#256abf", "#1c5cab", "#184f95", "#104281", "#0d366b"];
const INK = "#18222f";

const CROSS = "M0 -11V-5M0 5V11M-11 0H-5M5 0H11";
/** The estimated transmitter: a crosshair, so it never reads as one more place. White halo for the tiles. */
export const TX_MARK =
  `<svg viewBox="-12 -12 24 24" width="24" height="24" aria-hidden="true">` +
  `<g fill="none" stroke="#fff" stroke-width="4.5"><circle r="5"/><path d="${CROSS}"/></g>` +
  `<g fill="none" stroke="${INK}" stroke-width="2"><circle r="5"/><path d="${CROSS}"/></g></svg>`;

export function strengthColor(db: number, lo: number, hi: number): string {
  const t = hi > lo ? (db - lo) / (hi - lo) : 0.5;
  return STRENGTH[Math.min(STRENGTH.length - 1, Math.max(0, Math.round(t * (STRENGTH.length - 1))))];
}

/** A point `m` metres from `from` towards `deg` (from north). */
function towards(from: { lat: number; lon: number }, deg: number, m: number): L.LatLngTuple {
  const r = (deg * Math.PI) / 180;
  return [from.lat + (m * Math.cos(r)) / 110_540, from.lon + (m * Math.sin(r)) / (111_320 * Math.cos((from.lat * Math.PI) / 180))];
}

export function PlacesMap({
  places,
  estimate,
  home,
  spread,
}: {
  places: Sighting[];
  estimate: Located | null;
  home: { lat: number; lon: number } | null;
  spread: number;
}) {
  const el = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layer = useRef<L.LayerGroup | null>(null);
  const fitted = useRef(false);
  const lang = getLang();

  useEffect(() => {
    const m = L.map(el.current!, { zoomControl: true, scrollWheelZoom: false }).setView([52, 19.4], 6);
    L.tileLayer(TILES, { maxZoom: 18, attribution: ATTRIBUTION }).addTo(m);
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
    const bounds = L.latLngBounds([]);
    const dbs = places.map((p) => p.peakDb);
    const lo = Math.min(...dbs);
    const hi = Math.max(...dbs);

    if (estimate && !estimate.outside) {
      const c = L.circle([estimate.lat, estimate.lon], {
        radius: estimate.radiusM,
        color: INK,
        weight: 1.5,
        dashArray: "6 5",
        fillColor: INK,
        fillOpacity: 0.06,
        interactive: false,
      }).addTo(g);
      bounds.extend(c.getLatLng().toBounds(estimate.radiusM * 2));
    }
    if (estimate?.outside) {
      // from the middle of the places, a bit beyond their edge
      const mid = { lat: places.reduce((a, p) => a + p.lat, 0) / places.length, lon: places.reduce((a, p) => a + p.lon, 0) / places.length };
      const end = towards(mid, estimate.bearingDeg, Math.max(spread * 0.9, 300));
      L.polyline([[mid.lat, mid.lon], end], { color: INK, weight: 2, dashArray: "6 5", interactive: false }).addTo(g);
      const icon = L.divIcon({
        className: "tx-arrow",
        iconSize: [22, 22],
        iconAnchor: [11, 11],
        html:
          `<svg viewBox="-11 -11 22 22" width="22" height="22" style="transform: rotate(${estimate.bearingDeg}deg)" aria-hidden="true">` +
          `<path d="M0 -10 L7 6 L0 2 L-7 6 Z" fill="${INK}" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>`,
      });
      L.marker(end, { icon, keyboard: false }).bindTooltip(tr("Transmitter somewhere this way")).addTo(g);
      bounds.extend(end);
    }

    // weakest first, so the strong places sit on top
    for (const p of [...places].sort((a, b) => a.peakDb - b.peakDb)) {
      L.circleMarker([p.lat, p.lon], {
        radius: 6,
        color: "#fff",
        weight: 2,
        fillColor: strengthColor(p.peakDb, lo, hi),
        fillOpacity: 1,
      })
        .bindTooltip(`${p.peakDb >= 0 ? "+" : "−"}${Math.abs(p.peakDb).toFixed(0)} dB, ${ago(p.time)}, ±${Math.round(p.accuracy)} m`)
        .addTo(g);
      bounds.extend([p.lat, p.lon]);
    }
    // the estimate goes on top of the places, which crowd round it
    if (estimate && !estimate.outside) {
      const icon = L.divIcon({ className: "tx-mark", iconSize: [24, 24], iconAnchor: [12, 12], html: TX_MARK });
      L.marker([estimate.lat, estimate.lon], { icon, keyboard: false, zIndexOffset: 1000 })
        .bindTooltip(tr("Transmitter somewhere here, ±{radius} m", { radius: Math.round(estimate.radiusM) }))
        .addTo(g);
    }
    if (home) {
      L.circleMarker([home.lat, home.lon], { radius: 6, color: INK, weight: 2, fillColor: "#f7f9fb", fillOpacity: 1 })
        .bindTooltip(tr("You"))
        .addTo(g);
    }
    // frame the places once, then leave panning and zooming to the user
    if (!fitted.current && bounds.isValid()) {
      m.fitBounds(bounds.pad(0.15), { maxZoom: 17 });
      fitted.current = true;
    }
  }, [places, estimate, home, spread, lang]);

  return <div ref={el} className="places-map" role="img" aria-label={tr("Map of places where this signal is heard")} />;
}
