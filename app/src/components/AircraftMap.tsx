// Aircraft from Mode S on a map: an arrow along each one's track, its recent path and the listener's own position
// when the browser gives it.
import L from "leaflet";
import { useEffect } from "react";

import { getLang, tr } from "../i18n.ts";
import type { Aircraft } from "../radio/protocol.ts";
import { arrow, homeMark, named, paint, useMap, type Point } from "./map.ts";

export function label(a: Aircraft): string {
  return a.callsign || a.icao;
}

export function AircraftMap({ aircraft, home }: { aircraft: Aircraft[]; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(13);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const points: L.LatLngTuple[] = [];
    if (home) {
      homeMark(home).addTo(g);
      points.push([home.lat, home.lon]);
    }
    for (const a of aircraft) {
      if (a.lat === null || a.lon === null) continue;
      if (a.trail.length > 1) {
        L.polyline(
          a.trail.map((t) => [t[0], t[1]] as L.LatLngTuple),
          { color: paint("air"), weight: 2, opacity: 0.6 },
        ).addTo(g);
      }
      L.marker([a.lat, a.lon], { icon: named(arrow(paint("air"), a.track_deg ?? 0), label(a), 22), title: `${label(a)} (${a.icao})`, keyboard: false }).addTo(g);
      points.push([a.lat, a.lon]);
    }
    // frame the scene once, then leave panning and zooming to the user
    if (!fitted.current && points.length) {
      m.fitBounds(L.latLngBounds(points).pad(0.25), { maxZoom: 9 });
      fitted.current = points.length;
    }
  }, [aircraft, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Aircraft map")} />
    </div>
  );
}
