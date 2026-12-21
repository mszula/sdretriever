// Where a signal was heard: a dot per place, larger and warmer where it was stronger, and the transmitter's
// estimated whereabouts (a dashed circle) or, when it lies beyond the places, an arrow its way.
import L from "leaflet";
import { useEffect } from "react";

import { ago, getLang, num, tr } from "../i18n.ts";
import type { Sighting } from "../inventory.ts";
import type { Located } from "../locate.ts";
import { INK, arrow, estimateIcon, homeMark, levelColour, useMap, type Point } from "./map.ts";

/** A point `m` metres from `from` towards `deg` (from north). */
function towards(from: Point, deg: number, m: number): L.LatLngTuple {
  const r = (deg * Math.PI) / 180;
  return [from.lat + (m * Math.cos(r)) / 110_540, from.lon + (m * Math.sin(r)) / (111_320 * Math.cos((from.lat * Math.PI) / 180))];
}

export function PlacesMap({ places, estimate, home, spread }: { places: Sighting[]; estimate: Located | null; home: Point | null; spread: number }) {
  const { el, map, layer, fitted } = useMap(18);
  const lang = getLang();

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
      const icon = L.divIcon({ className: "map-mark", iconSize: [22, 22], iconAnchor: [11, 11], html: arrow(INK, estimate.bearingDeg) });
      L.marker(end, { icon, keyboard: false }).bindTooltip(tr("Transmitter somewhere this way")).addTo(g);
      bounds.extend(end);
    }

    // weakest first, so the strong places sit on top
    for (const p of [...places].sort((a, b) => a.peakDb - b.peakDb)) {
      const t = hi > lo ? (p.peakDb - lo) / (hi - lo) : 0.5;
      L.circleMarker([p.lat, p.lon], { radius: 5 + 3 * t, color: "var(--surface)", weight: 2, fillColor: levelColour(t), fillOpacity: 1 })
        .bindTooltip(`${p.peakDb >= 0 ? "+" : "−"}${num(Math.abs(p.peakDb))} dB, ${ago(p.time)}, ±${Math.round(p.accuracy)} m`)
        .addTo(g);
      bounds.extend([p.lat, p.lon]);
    }
    // the estimate goes on top of the places, which crowd round it
    if (estimate && !estimate.outside) {
      L.marker([estimate.lat, estimate.lon], { icon: estimateIcon(), keyboard: false, zIndexOffset: 1000 })
        .bindTooltip(tr("Transmitter somewhere here, ±{radius} m", { radius: Math.round(estimate.radiusM) }))
        .addTo(g);
    }
    if (home) homeMark(home).addTo(g);
    // frame the places once, then leave panning and zooming to the user
    if (!fitted.current && bounds.isValid()) {
      m.fitBounds(bounds.pad(0.15), { maxZoom: 17 });
      fitted.current = places.length;
    }
  }, [places, estimate, home, spread, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Map of places where this signal is heard")} />
    </div>
  );
}
