// LoRa nodes and stations that say where they are, on a map. Only the last place of each: nobody is followed.
import L from "leaflet";
import { useEffect } from "react";

import { getLang, tr } from "../i18n.ts";
import { ismFacts, ismModel, type HeardDevice } from "../ism.ts";
import { escape, homeMark, named, paint, shape, useMap, type Point } from "./map.ts";

const MARK = paint("data");

export function LoraMap({ devices, home }: { devices: HeardDevice[]; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(16);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const bounds = L.latLngBounds([]);
    for (const { d } of devices) {
      const ev = d.message;
      const at: L.LatLngTuple = [Number(ev.lat), Number(ev.lon)];
      if (ev.accuracy_m) L.circle(at, { radius: Number(ev.accuracy_m), color: MARK, weight: 1, dashArray: "4 4", fillOpacity: 0.05, interactive: false }).addTo(g);
      const name = String(ev.name ?? ev.id);
      L.marker(at, { icon: named(shape(`<circle r="5.5" fill="${MARK}"/>`), name, 20), keyboard: false })
        .bindTooltip(escape(`${ismModel(ev)} ${name}: ${ismFacts(ev, home).join(", ")}`))
        .addTo(g);
      bounds.extend(at);
    }
    if (home) {
      homeMark(home).addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when a new node shows up, so the user's panning and zooming stay
    if (bounds.isValid() && devices.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.2), { maxZoom: 13 });
      fitted.current = devices.length;
    }
  }, [devices, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Map of LoRa nodes")} />
    </div>
  );
}
