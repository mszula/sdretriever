// Aircraft that said where they were in a message: over HFDL, or to air traffic control inside ACARS.
import L from "leaflet";
import { useEffect } from "react";

import { clock, getLang, tr } from "../i18n.ts";
import { homeMark, named, paint, shape, useMap, type Point } from "./map.ts";

export type Placed = { name: string; lat: number; lon: number; there: number };

const MARK = shape(`<path d="M0 -7 L7 0 L0 7 L-7 0 Z" fill="${paint("air")}"/>`);

export function PlaneMap({ planes, home }: { planes: Placed[]; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(10);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const bounds = L.latLngBounds([]);
    for (const a of planes) {
      L.marker([a.lat, a.lon], { icon: named(MARK, a.name, 20), title: `${a.name}, ${clock(a.there)}`, keyboard: false }).addTo(g);
      bounds.extend([a.lat, a.lon]);
    }
    if (home) {
      homeMark(home).addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when a new one shows up, so the user's panning and zooming stay
    if (planes.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.25), { maxZoom: 6 });
      fitted.current = planes.length;
    }
  }, [planes, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Aircraft map")} />
    </div>
  );
}
