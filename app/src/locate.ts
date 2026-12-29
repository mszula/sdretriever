// Roughly where a transmitter is, from the places it was heard and how strongly. Received power falls with distance
// as P = P0 - 10·n·log10(d), so with a few places spread out the strength gradient points at the source. The
// unknowns (where, and P0) are found by a grid search; the path loss exponent n is fixed at a suburban 3. Signal
// strength is a poor ruler (antenna, walls, multipath: easily ±6 dB), so the answer comes with a radius, and when the
// best fit runs off the searched area only the direction is given.
import { num, tr } from "./i18n.ts";
import type { Sighting } from "./inventory.ts";

export type Located = {
  lat: number;
  lon: number;
  /** About a 68% chance the transmitter is within this many metres of lat/lon (along the region's long side). */
  radiusM: number;
  /** The likely region runs off the searched area: only the direction is worth anything. */
  outside: boolean;
  /** From the middle of the places to the estimate, degrees clockwise from north. */
  bearingDeg: number;
  /** Distinct places used. */
  places: number;
};

export type Estimate =
  | { ok: true; at: Located }
  /** few: under 3 distinct places; close: all within a stone's throw; flat: the strength changes no more than
   *  readings scatter anyway;
   *  vague: the strengths agree with no particular place or direction. */
  | { ok: false; reason: "few" | "close" | "flat" | "vague"; places: number };

const EXPONENT = 3;
/** The smallest believable scatter of a strength reading, dB. */
const MIN_SIGMA_DB = 4;
const GRID = 81;
const MIN_PLACES = 3;
const MIN_SPREAD_M = 150;
/** Chi-square for 2 degrees of freedom at 95%: how much better than "same strength everywhere" a place must fit. */
const CHI2_95 = 6;
/** Sightings closer than this are one place (their strengths are averaged). */
const CLUSTER_M = 30;
/** Positions vaguer than this (a browser guess from an IP address) are left out. */
const MAX_ACCURACY_M = 300;
/** Chi-square for 2 degrees of freedom at 68%. */
const CHI2_68 = 2.3;
const MIN_RADIUS_M = 50;

const M_PER_DEG_LAT = 110_540;
const M_PER_DEG_LON = 111_320;

type Pt = { x: number; y: number; db: number; n: number };

export function locate(sightings: Sighting[]): Estimate {
  const usable = sightings.filter((s) => s.accuracy <= MAX_ACCURACY_M);
  if (!usable.length) return { ok: false, reason: "few", places: 0 };
  const lat0 = usable.reduce((a, s) => a + s.lat, 0) / usable.length;
  const lon0 = usable.reduce((a, s) => a + s.lon, 0) / usable.length;
  const kx = M_PER_DEG_LON * Math.cos((lat0 * Math.PI) / 180);

  // one point per place: repeated readings at the same spot average out
  const pts: Pt[] = [];
  for (const s of usable) {
    const x = (s.lon - lon0) * kx;
    const y = (s.lat - lat0) * M_PER_DEG_LAT;
    const near = pts.find((p) => Math.hypot(p.x - x, p.y - y) < CLUSTER_M);
    if (near) {
      near.x = (near.x * near.n + x) / (near.n + 1);
      near.y = (near.y * near.n + y) / (near.n + 1);
      near.db = (near.db * near.n + s.peakDb) / (near.n + 1);
      near.n++;
    } else {
      pts.push({ x, y, db: s.peakDb, n: 1 });
    }
  }
  const places = pts.length;
  if (places < MIN_PLACES) return { ok: false, reason: "few", places };
  let spread = 0;
  for (const a of pts) for (const b of pts) spread = Math.max(spread, Math.hypot(a.x - b.x, a.y - b.y));
  if (spread < MIN_SPREAD_M) return { ok: false, reason: "close", places };

  // a square around the places, wide enough for a transmitter well outside them
  const xs = pts.map((p) => p.x);
  const ys = pts.map((p) => p.y);
  const cx = (Math.min(...xs) + Math.max(...xs)) / 2;
  const cy = (Math.min(...ys) + Math.max(...ys)) / 2;
  const half = spread / 2 + Math.max(spread, 500);
  const step = (2 * half) / (GRID - 1);
  const v = new Float64Array(places);
  // the unknown P0 is the mean of the readings corrected for distance; what is left over is the misfit
  const misfit = (x: number, y: number) => {
    let mean = 0;
    for (let k = 0; k < places; k++) {
      const d = Math.max(Math.hypot(x - pts[k].x, y - pts[k].y), 15);
      v[k] = pts[k].db + 10 * EXPONENT * Math.log10(d);
      mean += v[k];
    }
    mean /= places;
    let r = 0;
    for (let k = 0; k < places; k++) r += (v[k] - mean) ** 2;
    return r;
  };
  const res = new Float64Array(GRID * GRID);
  let best = 0;
  for (let j = 0; j < GRID; j++)
    for (let i = 0; i < GRID; i++) {
      res[j * GRID + i] = misfit(cx - half + i * step, cy - half + j * step);
      if (res[j * GRID + i] < res[best]) best = j * GRID + i;
    }
  let bx = cx - half + (best % GRID) * step;
  let by = cy - half + Math.floor(best / GRID) * step;
  let bestRes = res[best];
  // a finer look round the best cell: the coarse grid alone is tens of metres per step
  const fine = step / 10;
  const [fx, fy] = [bx, by];
  for (let j = -15; j <= 15; j++)
    for (let i = -15; i <= 15; i++) {
      const r = misfit(fx + i * fine, fy + j * fine);
      if (r < bestRes) [bestRes, bx, by] = [r, fx + i * fine, fy + j * fine];
    }
  // the readings' own scatter around the best fit, but never believed tighter than a few dB
  const dof = places - 3;
  const sigma2 = Math.max(dof > 0 ? bestRes / dof : 0, MIN_SIGMA_DB ** 2);
  // the strengths must vary with place more than readings scatter anyway: compare with one strength everywhere
  const meanDb = pts.reduce((a, p) => a + p.db, 0) / places;
  const flat = pts.reduce((a, p) => a + (p.db - meanDb) ** 2, 0);
  if ((flat - bestRes) / sigma2 < CHI2_95) return { ok: false, reason: "flat", places };
  // signal strength never pins a transmitter down to less than this, whatever the fit says
  let radius = Math.max(step / 2, MIN_RADIUS_M);
  let outside = false;
  for (let j = 0; j < GRID; j++) {
    for (let i = 0; i < GRID; i++) {
      if ((res[j * GRID + i] - bestRes) / sigma2 > CHI2_68) continue;
      if (i === 0 || j === 0 || i === GRID - 1 || j === GRID - 1) outside = true;
      radius = Math.max(radius, Math.hypot(cx - half + i * step - bx, cy - half + j * step - by));
    }
  }
  // open-ended and pointing back at the places themselves: the strengths say nothing useful
  if (outside && Math.hypot(bx - cx, by - cy) < spread / 2) return { ok: false, reason: "vague", places };
  // far away, the fit just slides along the grid's edge (into a corner, where it is farthest): the direction is
  // better read from the strength's slope across the places
  const [gx, gy] = outside ? slope(pts) : [bx - cx, by - cy];
  const bearingDeg = ((Math.atan2(gx, gy) * 180) / Math.PI + 360) % 360;
  return {
    ok: true,
    at: { lat: lat0 + by / M_PER_DEG_LAT, lon: lon0 + bx / kx, radiusM: radius, outside, bearingDeg, places },
  };
}

/** The least-squares plane through the strengths: which way, in metres east and north, they grow. */
function slope(pts: Pt[]): [number, number] {
  const n = pts.length;
  const mx = pts.reduce((a, p) => a + p.x, 0) / n;
  const my = pts.reduce((a, p) => a + p.y, 0) / n;
  const md = pts.reduce((a, p) => a + p.db, 0) / n;
  let sxx = 0, sxy = 0, syy = 0, sxd = 0, syd = 0;
  for (const p of pts) {
    const x = p.x - mx, y = p.y - my, d = p.db - md;
    sxx += x * x;
    sxy += x * y;
    syy += y * y;
    sxd += x * d;
    syd += y * d;
  }
  const det = sxx * syy - sxy * sxy;
  if (Math.abs(det) < 1e-9) return [sxd, syd]; // all on a line: along it
  return [(syy * sxd - sxy * syd) / det, (sxx * syd - sxy * sxd) / det];
}

/** The greatest distance between any two sightings, metres. */
export function spreadM(sightings: Sighting[]): number {
  let m = 0;
  for (let i = 0; i < sightings.length; i++)
    for (let j = i + 1; j < sightings.length; j++) m = Math.max(m, offset(sightings[i], sightings[j]).m);
  return m;
}

/** "350 m", "1.2 km". */
export function formatDistance(m: number): string {
  if (m < 1000) return `${Math.max(10, Math.round(m / 10) * 10)} m`;
  return `${num(m / 1000, m < 10_000 ? 1 : 0)} km`;
}

const DIRECTIONS = [
  () => tr("north"),
  () => tr("northeast"),
  () => tr("east"),
  () => tr("southeast"),
  () => tr("south"),
  () => tr("southwest"),
  () => tr("west"),
  () => tr("northwest"),
];

/** "northeast": the nearest of eight compass directions, as a noun ("2 km northeast"; Polish puts it after "na"). */
export function compass(deg: number): string {
  return DIRECTIONS[Math.round((((deg % 360) + 360) % 360) / 45) % 8]();
}

/** Distance and bearing from a to b, metres and degrees from north, as if the ground were flat: up to some hundreds of kilometres. */
export function offset(a: { lat: number; lon: number }, b: { lat: number; lon: number }): { m: number; deg: number } {
  const kx = M_PER_DEG_LON * Math.cos((((a.lat + b.lat) / 2) * Math.PI) / 180);
  const dx = (b.lon - a.lon) * kx;
  const dy = (b.lat - a.lat) * M_PER_DEG_LAT;
  return { m: Math.hypot(dx, dy), deg: ((Math.atan2(dx, dy) * 180) / Math.PI + 360) % 360 };
}

/** The same over the round Earth, the shortest way. */
export function farOffset(a: { lat: number; lon: number }, b: { lat: number; lon: number }): { m: number; deg: number } {
  const [p, q, d] = [a.lat, b.lat, b.lon - a.lon].map((x) => (x * Math.PI) / 180);
  const h = Math.sin((q - p) / 2) ** 2 + Math.cos(p) * Math.cos(q) * Math.sin(d / 2) ** 2;
  const deg = Math.atan2(Math.sin(d) * Math.cos(q), Math.cos(p) * Math.sin(q) - Math.sin(p) * Math.cos(q) * Math.cos(d));
  return { m: 2 * 6_371_000 * Math.asin(Math.min(1, Math.sqrt(h))), deg: ((deg * 180) / Math.PI + 360) % 360 };
}
