// How far the antenna hears in each direction, north up: the farthest place an aircraft was heard at, by sector of the
// compass (reach.ts). Without the listener's own position there is nothing to measure from, so it offers the location.
import { tr } from "../i18n.ts";
import { compass, formatDistance } from "../locate.ts";
import { reach, SECTORS, type Placed } from "../reach.ts";
import { store, useStore } from "../store.ts";
import type { Point } from "./map.ts";
import { Facts, LinkButton } from "./ui.tsx";

/** Outer rings to choose from, km: the first that holds the farthest aircraft. */
const RINGS_KM = [25, 50, 100, 150, 200, 300, 400, 600];
/** The outer ring's radius in the drawing, which is 200 across, with room below it for its distance. */
const R = 84;

export function ReachBlock({ aircraft, home }: { aircraft: Placed[]; home: Point | null }) {
  const { geo, playback } = useStore();
  if (!home) {
    if (geo.status !== "off" || playback || !aircraft.some((a) => a.lat !== null || a.trail.length > 0)) return null;
    return <Facts rows={[[tr("Antenna reach"), <LinkButton key="geo" onClick={() => store.geo.start()}>{tr("Turn on location")}</LinkButton>]]} />;
  }
  const r = reach(aircraft, home);
  if (!r.farthest) return null;
  const far = tr("up to {distance} {direction}", { distance: formatDistance(r.farthest.m), direction: compass(r.farthest.deg) });
  return (
    <div className="constellation-row">
      <ReachPlot sectors={r.sectors} farthest={r.farthest.m} />
      <Facts rows={[[tr("Antenna reach"), far]]} />
    </div>
  );
}

function ReachPlot({ sectors, farthest }: { sectors: number[]; farthest: number }) {
  const ring = (RINGS_KM.find((km) => km * 1000 >= farthest) ?? RINGS_KM[RINGS_KM.length - 1]) * 1000;
  const step = (2 * Math.PI) / SECTORS;
  const at = (m: number, a: number) => {
    const r = Math.min(1, m / ring) * R;
    return `${(r * Math.sin(a)).toFixed(1)},${(-r * Math.cos(a)).toFixed(1)}`;
  };
  // each sector an arc's chord at its distance, empty ones at the centre
  const points = sectors.flatMap((m, s) => [at(m, s * step), at(m, (s + 1) * step)]);
  return (
    <svg className="constellation reach" data-fam="air" viewBox="-100 -100 200 200" role="img" aria-label={tr("Farthest aircraft in each direction")}>
      <circle className="axis" r={R} />
      <circle className="axis" r={R / 2} />
      <line className="axis north" x1={0} x2={0} y1={-R} y2={-R - 10} />
      <polygon className="area" points={points.join(" ")} />
      <circle className="home" r={3} />
      <text className="scale" x={0} y={R + 14}>
        {formatDistance(ring)}
      </text>
    </svg>
  );
}
