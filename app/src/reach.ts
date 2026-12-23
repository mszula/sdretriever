// How far the antenna hears, by direction: the farthest place an aircraft was heard at, in each sector of the compass.
// It is measured from the listener's own position, so it needs the location on. The aircraft are the ones kept for the
// visit (aircraft.ts), so another place has its own reach.
import { offset } from "./locate.ts";

export const SECTORS = 36;
/** Farther than the radio horizon of an airliner at its ceiling: a bad position, not reach. */
const HORIZON_M = 600_000;

/** An aircraft as Mode S and UAT give it: where it is now, and where it was (lat, lon first). */
export type Placed = { lat: number | null; lon: number | null; trail: readonly (readonly number[])[] };

/** `sectors`: the farthest distance heard in each, metres, clockwise from north; `aircraft`: how many had a place. */
export type Reach = { sectors: number[]; farthest: { m: number; deg: number } | null; aircraft: number };

export function reach(aircraft: Placed[], home: { lat: number; lon: number }): Reach {
  const sectors: number[] = new Array(SECTORS).fill(0);
  let farthest: Reach["farthest"] = null;
  let placed = 0;
  for (const a of aircraft) {
    const points = a.trail.map((t) => ({ lat: t[0], lon: t[1] }));
    if (a.lat !== null && a.lon !== null) points.push({ lat: a.lat, lon: a.lon });
    let heard = false;
    for (const p of points) {
      const o = offset(home, p);
      if (o.m > HORIZON_M) continue;
      heard = true;
      const s = Math.floor(o.deg / (360 / SECTORS)) % SECTORS;
      sectors[s] = Math.max(sectors[s], o.m);
      if (!farthest || o.m > farthest.m) farthest = o;
    }
    if (heard) placed++;
  }
  return { sectors, farthest, aircraft: placed };
}
