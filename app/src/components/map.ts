// What the maps share: OpenStreetMap tiles, the marks printed on them and a hook that keeps one Leaflet map alive.
// Colours are the page's own variables, so a map follows the theme without being drawn again.
import L from "leaflet";
import "leaflet/dist/leaflet.css";
import { useEffect, useRef, type RefObject } from "react";

import { tr } from "../i18n.ts";
import type { Ink } from "../inks.ts";

// One constant, so a self-hosted or commercial tile server is a one-line change (OSM's own servers are fine for
// personal use, not for heavy traffic).
const TILES = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
const ATTRIBUTION = '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a>';

export type Point = { lat: number; lon: number };
export const paint = (ink: Ink) => `var(--paint-${ink})`;
export const INK = "var(--ink)";
const HALO = "var(--surface)";

export const escape = (t: string) => t.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

/** A map in `el`. `fitted` is for the caller: how much was on the map when it was last framed. */
export function useMap(maxZoom: number): { el: RefObject<HTMLDivElement | null>; map: RefObject<L.Map | null>; layer: RefObject<L.LayerGroup | null>; fitted: RefObject<number> } {
  const el = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layer = useRef<L.LayerGroup | null>(null);
  const fitted = useRef(0);
  useEffect(() => {
    // the whole world until there is something to frame
    const m = L.map(el.current!, { zoomControl: true, scrollWheelZoom: false }).setView([25, 10], 2);
    L.tileLayer(TILES, { maxZoom, attribution: ATTRIBUTION }).addTo(m);
    layer.current = L.layerGroup().addTo(m);
    map.current = m;
    // the card and the page change width: Leaflet does not notice by itself
    const ro = new ResizeObserver(() => m.invalidateSize());
    ro.observe(el.current!);
    return () => {
      ro.disconnect();
      m.remove();
      map.current = null;
      fitted.current = 0;
    };
  }, []);
  return { el, map, layer, fitted };
}

/** The listener: a lit lamp. */
export function homeMark(home: Point): L.CircleMarker {
  return L.circleMarker([home.lat, home.lon], { radius: 6, color: INK, weight: 2.5, fillColor: "var(--lamp)", fillOpacity: 1 }).bindTooltip(tr("You"));
}

/** An arrowhead pointing along a course (a number even where a copy that was read in holds something else). */
export const arrow = (colour: string, deg: number, size = 22) =>
  `<svg viewBox="-11 -11 22 22" width="${size}" height="${size}" style="transform: rotate(${Number(deg)}deg)" aria-hidden="true">` +
  `<path d="M0 -10 L6 8 L0 4 L-6 8 Z" fill="${colour}" stroke="${HALO}" stroke-width="1.5" stroke-linejoin="round"/></svg>`;

/** A shape of its own, in the middle of a 20 px mark. */
export const shape = (body: string) => `<svg viewBox="-10 -10 20 20" width="20" height="20" aria-hidden="true"><g stroke="${HALO}" stroke-width="1.5">${body}</g></svg>`;

/** A mark with a name next to it. */
export const named = (html: string, name: string, size: number) =>
  L.divIcon({ className: "map-mark", iconSize: [size, size], iconAnchor: [size / 2, size / 2], html: `${html}<span>${escape(name)}</span>` });

const CROSS = "M0 -11V-5M0 5V11M-11 0H-5M5 0H11";
/** An estimate (a transmitter, a landing spot): a crosshair, so it never reads as one more place. */
export const ESTIMATE =
  `<svg viewBox="-12 -12 24 24" width="24" height="24" aria-hidden="true">` +
  `<g fill="none" stroke="${HALO}" stroke-width="4.5"><circle r="5"/><path d="${CROSS}"/></g>` +
  `<g fill="none" stroke="${INK}" stroke-width="2"><circle r="5"/><path d="${CROSS}"/></g></svg>`;
export const estimateIcon = () => L.divIcon({ className: "map-mark", iconSize: [24, 24], iconAnchor: [12, 12], html: ESTIMATE });

/** Quiet to loud in the colours of the waterfall, `t` 0–1; without its palest end, which a map would swallow. */
export function levelColour(t: number): string {
  const x = Math.max(0, Math.min(1, t)) * 3;
  const k = Math.min(2, Math.floor(x));
  return `color-mix(in oklab, var(--heat-${k + 2}) ${Math.round((x - k) * 100)}%, var(--heat-${k + 1}))`;
}
export const LEVEL_RAMP = "linear-gradient(to right, var(--heat-1), var(--heat-2), var(--heat-3), var(--heat-4))";
