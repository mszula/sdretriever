// Where a satellite is and when it passes over: SGP4, the model its published elements are made for (Hoots and Roehrich,
// Spacetrack Report No. 3, 1980, with the corrections of Vallado et al., AIAA 2006-6753), for orbits shorter than 225
// minutes only, which is every satellite heard here. The code is our own. Elements a few days old put a low satellite
// within seconds of where it is.

/** Mean elements of a satellite, as CelesTrak gives them (the OMM of CCSDS 502.0). Angles in degrees. */
export type Elements = {
  id: number;
  name: string;
  /** When they hold, ms since the epoch. */
  at: number;
  /** Revolutions a day. */
  motion: number;
  ecc: number;
  inc: number;
  node: number;
  perigee: number;
  anomaly: number;
  /** Drag, 1 / Earth radii. */
  drag: number;
};

export type Place = { lat: number; lon: number };
/** How a satellite is seen: degrees over the horizon, degrees from north, km away and km/s of moving away. */
export type Look = { el: number; az: number; km: number; away: number };
export type Pass = { rise: number; set: number; top: number; /** The highest it gets, degrees. */ el: number; riseAz: number; topAz: number; setAz: number };

// WGS 72, which the elements are fitted with
const EARTH_KM = 6378.135;
const KE = 60 / Math.sqrt(EARTH_KM ** 3 / 398600.8);
const J2 = 1.082616e-3;
const J3 = -2.53881e-6;
const J4 = -1.65597e-6;
const RAD = Math.PI / 180;
const TAU = 2 * Math.PI;
/** The Earth's turn, radians a second. */
const SPIN = 7.292115e-5;
const DAY_MS = 86_400_000;

/** Position (km) and velocity (km/s) in the frame of the equator and the mean equinox of date. */
type State = { r: [number, number, number]; v: [number, number, number] };

/** The satellite's motion: its state `ms` since the epoch. Null when the orbit is not one that this holds for, or has decayed. */
export function motionOf(e: Elements): ((ms: number) => State | null) | null {
  const n0 = (e.motion * TAU) / 1440;
  const i0 = e.inc * RAD;
  const e0 = e.ecc;
  if (!(n0 > TAU / 225) || !(e0 >= 0 && e0 < 1)) return null;
  const cosi = Math.cos(i0);
  const sini = Math.sin(i0);
  const theta2 = cosi * cosi;
  const x3thm1 = 3 * theta2 - 1;
  const x1mth2 = 1 - theta2;
  const x7thm1 = 7 * theta2 - 1;
  const beta2 = 1 - e0 * e0;
  const beta = Math.sqrt(beta2);
  // Kozai's mean motion to Brouwer's
  const d = (0.75 * J2 * x3thm1) / (beta * beta2);
  const a1 = (KE / n0) ** (2 / 3);
  const d1 = d / (a1 * a1);
  const ad = a1 * (1 - d1 * d1 - d1 * (1 / 3 + (134 * d1 * d1) / 81));
  const n = n0 / (1 + d / (ad * ad));
  const a = (KE / n) ** (2 / 3);
  const perigeeKm = (a * (1 - e0) - 1) * EARTH_KM;
  // the atmosphere's density: lower orbits have it start lower
  let s4 = 78 / EARTH_KM + 1;
  let qoms = ((120 - 78) / EARTH_KM) ** 4;
  if (perigeeKm < 156) {
    const s = perigeeKm < 98 ? 20 : perigeeKm - 78;
    qoms = ((120 - s) / EARTH_KM) ** 4;
    s4 = s / EARTH_KM + 1;
  }
  const p = a * beta2;
  const pinv2 = 1 / (p * p);
  const tsi = 1 / (a - s4);
  const eta = a * e0 * tsi;
  const eta2 = eta * eta;
  const eeta = e0 * eta;
  const psi2 = Math.abs(1 - eta2);
  const coef = qoms * tsi ** 4;
  const coef1 = coef / psi2 ** 3.5;
  const c2 = coef1 * n * (a * (1 + 1.5 * eta2 + eeta * (4 + eta2)) + ((0.375 * J2 * tsi) / psi2) * x3thm1 * (8 + 3 * eta2 * (8 + eta2)));
  const c1 = e.drag * c2;
  const c3 = e0 > 1e-4 ? (-2 * coef * tsi * (J3 / J2) * n * sini) / e0 : 0;
  const w0 = e.perigee * RAD;
  const c4 =
    2 * n * coef1 * a * beta2 *
    (eta * (2 + 0.5 * eta2) + e0 * (0.5 + 2 * eta2) - ((J2 * tsi) / (a * psi2)) * (-3 * x3thm1 * (1 - 2 * eeta + eta2 * (1.5 - 0.5 * eeta)) + 0.75 * x1mth2 * (2 * eta2 - eeta * (1 + eta2)) * Math.cos(2 * w0)));
  const c5 = 2 * coef1 * a * beta2 * (1 + 2.75 * (eta2 + eeta) + eeta * eta2);
  const t1 = 1.5 * J2 * pinv2 * n;
  const t2 = 0.5 * t1 * J2 * pinv2;
  const t3 = -0.46875 * J4 * pinv2 * pinv2 * n;
  const theta4 = theta2 * theta2;
  const mdot = n + 0.5 * t1 * beta * x3thm1 + 0.0625 * t2 * beta * (13 - 78 * theta2 + 137 * theta4);
  const wdot = -0.5 * t1 * (1 - 5 * theta2) + 0.0625 * t2 * (7 - 114 * theta2 + 395 * theta4) + t3 * (3 - 36 * theta2 + 49 * theta4);
  const hdot1 = -t1 * cosi;
  const nodedot = hdot1 + (0.5 * t2 * (4 - 19 * theta2) + 2 * t3 * (3 - 7 * theta2)) * cosi;
  const nodecf = 3.5 * beta2 * hdot1 * c1;
  const m0 = e.anomaly * RAD;
  const wcof = e.drag * c3 * Math.cos(w0);
  const mcof = e0 > 1e-4 ? (-2 / 3 * coef * e.drag) / eeta : 0;
  const delm0 = (1 + eta * Math.cos(m0)) ** 3;
  const sinm0 = Math.sin(m0);
  const lcof = (-0.25 * (J3 / J2) * sini * (3 + 5 * cosi)) / Math.max(1 + cosi, 1.5e-12);
  const aycof = -0.5 * (J3 / J2) * sini;
  // below 220 km the drag's higher terms do more harm than good
  const simple = perigeeKm < 220;
  const c12 = c1 * c1;
  const d2 = 4 * a * tsi * c12;
  const t = (d2 * tsi * c1) / 3;
  const d3 = (17 * a + s4) * t;
  const d4 = 0.5 * t * a * tsi * (221 * a + 31 * s4) * c1;
  const t2cof = 1.5 * c1;
  const t3cof = d2 + 2 * c12;
  const t4cof = 0.25 * (3 * d3 + c1 * (12 * d2 + 10 * c12));
  const t5cof = 0.2 * (3 * d4 + 12 * c1 * d3 + 6 * d2 * d2 + 15 * c12 * (2 * d2 + c12));

  return (ms) => {
    const min = (ms - e.at) / 60_000;
    // secular: the pull of the flattened Earth and the drag
    let m = m0 + mdot * min;
    let w = w0 + wdot * min;
    const min2 = min * min;
    const node = e.node * RAD + nodedot * min + nodecf * min2;
    let shrink = 1 - c1 * min;
    let circle = e.drag * c4 * min;
    let along = t2cof * min2;
    if (!simple) {
      const drift = wcof * min + mcof * ((1 + eta * Math.cos(m)) ** 3 - delm0);
      m += drift;
      w -= drift;
      shrink -= min2 * (d2 + min * (d3 + min * d4));
      circle += e.drag * c5 * (Math.sin(m) - sinm0);
      along += min2 * min * (t3cof + min * (t4cof + min * t5cof));
    }
    const am = a * shrink * shrink;
    const em = Math.max(e0 - circle, 1e-6);
    if (em >= 1 || am < 0.95) return null;
    const nm = KE / am ** 1.5;
    const l = m + w + node + n * along;
    // long periods
    const axn = em * Math.cos(w);
    const inv = 1 / (am * (1 - em * em));
    const ayn = em * Math.sin(w) + inv * aycof;
    const u = (l + inv * lcof * axn - node) % TAU;
    // Kepler's equation
    let eo = u;
    for (let k = 0; k < 10; k++) {
      const s = Math.sin(eo);
      const c = Math.cos(eo);
      const step = Math.max(-0.95, Math.min(0.95, (u - ayn * c + axn * s - eo) / (1 - c * axn - s * ayn)));
      eo += step;
      if (Math.abs(step) < 1e-12) break;
    }
    const [sinE, cosE] = [Math.sin(eo), Math.cos(eo)];
    const ecosE = axn * cosE + ayn * sinE;
    const esinE = axn * sinE - ayn * cosE;
    const el2 = axn * axn + ayn * ayn;
    const pl = am * (1 - el2);
    if (pl < 0) return null;
    const rl = am * (1 - ecosE);
    const rdot = (Math.sqrt(am) * esinE) / rl;
    const rvdot = Math.sqrt(pl) / rl;
    const bl = Math.sqrt(1 - el2);
    const k = esinE / (1 + bl);
    const sinu = (am / rl) * (sinE - ayn - axn * k);
    const cosu = (am / rl) * (cosE - axn + ayn * k);
    const su = Math.atan2(sinu, cosu);
    const sin2u = 2 * cosu * sinu;
    const cos2u = 1 - 2 * sinu * sinu;
    // short periods
    const q1 = (0.5 * J2) / pl;
    const q2 = q1 / pl;
    const r = rl * (1 - 1.5 * q2 * bl * x3thm1) + 0.5 * q1 * x1mth2 * cos2u;
    if (r < 1) return null;
    const uk = su - 0.25 * q2 * x7thm1 * sin2u;
    const nk = node + 1.5 * q2 * cosi * sin2u;
    const ik = i0 + 1.5 * q2 * cosi * sini * cos2u;
    const vr = rdot - (nm * q1 * x1mth2 * sin2u) / KE;
    const vt = rvdot + (nm * q1 * (x1mth2 * cos2u + 1.5 * x3thm1)) / KE;
    const [su_, cu_, sn, cn, si, ci] = [Math.sin(uk), Math.cos(uk), Math.sin(nk), Math.cos(nk), Math.sin(ik), Math.cos(ik)];
    const out = [cn * cu_ - sn * ci * su_, sn * cu_ + cn * ci * su_, si * su_];
    const on = [-cn * su_ - sn * ci * cu_, -sn * su_ + cn * ci * cu_, si * cu_];
    const speed = (EARTH_KM * KE) / 60;
    return {
      r: out.map((x) => x * r * EARTH_KM) as State["r"],
      v: out.map((x, j) => (x * vr + on[j] * vt) * speed) as State["v"],
    };
  };
}

/** The angle from the equinox to Greenwich, radians (IAU 1982). */
export function greenwich(ms: number): number {
  const c = (ms / DAY_MS + 2440587.5 - 2451545) / 36525;
  const s = 67310.54841 + (876600 * 3600 + 8640184.812866) * c + 0.093104 * c * c - 6.2e-6 * c ** 3;
  return ((((s % 86400) + 86400) % 86400) / 86400) * TAU;
}

/** A place on the ground (WGS 84, at sea level), km from the Earth's centre and turning with it. */
function ground({ lat, lon }: Place): [number, number, number] {
  const [f, a] = [1 / 298.257223563, 6378.137];
  const [s, c] = [Math.sin(lat * RAD), Math.cos(lat * RAD)];
  const n = a / Math.sqrt(1 - f * (2 - f) * s * s);
  return [n * c * Math.cos(lon * RAD), n * c * Math.sin(lon * RAD), n * (1 - f) ** 2 * s];
}

/** How a satellite in motion is seen from a place. */
export function lookFrom(place: Place, motion: (ms: number) => State | null): (ms: number) => Look | null {
  const g = ground(place);
  const [sLat, cLat, sLon, cLon] = [Math.sin(place.lat * RAD), Math.cos(place.lat * RAD), Math.sin(place.lon * RAD), Math.cos(place.lon * RAD)];
  return (ms) => {
    const at = motion(ms);
    if (!at) return null;
    const turn = greenwich(ms);
    const [s, c] = [Math.sin(turn), Math.cos(turn)];
    // into the frame that turns with the Earth
    const x = at.r[0] * c + at.r[1] * s;
    const y = -at.r[0] * s + at.r[1] * c;
    const vx = at.v[0] * c + at.v[1] * s + SPIN * y;
    const vy = -at.v[0] * s + at.v[1] * c - SPIN * x;
    const [dx, dy, dz] = [x - g[0], y - g[1], at.r[2] - g[2]];
    const km = Math.hypot(dx, dy, dz);
    const up = dx * cLat * cLon + dy * cLat * sLon + dz * sLat;
    const east = -dx * sLon + dy * cLon;
    const north = -dx * sLat * cLon - dy * sLat * sLon + dz * cLat;
    return {
      el: Math.asin(up / km) / RAD,
      az: (Math.atan2(east, north) / RAD + 360) % 360,
      km,
      away: (dx * vx + dy * vy + dz * at.v[2]) / km,
    };
  };
}

const STEP_MS = 60_000;

/** The passes over a place that are on or begin between `from` and `to`, those that get at least `least` degrees high. */
export function passesOver(place: Place, e: Elements, from: number, to: number, least = 0): Pass[] {
  const motion = motionOf(e);
  if (!motion) return [];
  const look = lookFrom(place, motion);
  const el = (ms: number) => look(ms)?.el ?? -90;
  /** Where the elevation crosses the horizon between two moments. */
  const crossing = (a: number, b: number) => {
    const up = el(b) > 0;
    while (b - a > 500) {
      const mid = (a + b) / 2;
      if (el(mid) > 0 === up) b = mid;
      else a = mid;
    }
    return (a + b) / 2;
  };
  const passes: Pass[] = [];
  let ms = from;
  // a pass that is on already: back to where it began
  if (el(ms) > 0) for (let k = 0; k < 60 && el(ms) > 0; k++) ms -= STEP_MS;
  let up = el(ms) > 0;
  let rise = ms;
  for (; ms < to || up; ms += STEP_MS) {
    const next = el(ms + STEP_MS) > 0;
    if (next === up) {
      // it never sets, or not soon: no pass
      if (up && ms - rise > 6 * 3_600_000) break;
      continue;
    }
    up = next;
    const at = crossing(ms, ms + STEP_MS);
    if (up) {
      rise = at;
      continue;
    }
    // the top, by thirds: the elevation has one maximum in a pass
    let [a, b] = [rise, at];
    while (b - a > 500) {
      const third = (b - a) / 3;
      if (el(a + third) < el(b - third)) a += third;
      else b -= third;
    }
    const top = (a + b) / 2;
    const high = look(top)!;
    if (high.el >= least && at > from) passes.push({ rise, set: at, top, el: high.el, riseAz: look(rise)!.az, topAz: high.az, setAz: look(at)!.az });
  }
  return passes;
}

/** What a carrier at `hz` moves by when the transmitter moves away at `away` km/s, Hz. */
export const doppler = (hz: number, away: number): number => (-hz * away) / 299_792.458;

/** Elements from CelesTrak's CSV; lines it cannot read are left out. */
export function parseElements(csv: string): Elements[] {
  const [head, ...lines] = csv.trim().split(/\r?\n/);
  const cols = head.split(",");
  const at = (name: string) => cols.indexOf(name);
  const num = (f: string[], name: string) => (f[at(name)]?.trim() ? Number(f[at(name)]) : NaN);
  return lines.flatMap((line) => {
    const f = line.split(",");
    const epoch = f[at("EPOCH")]?.trim();
    const e: Elements = {
      id: num(f, "NORAD_CAT_ID"),
      name: f[at("OBJECT_NAME")]?.trim() ?? "",
      // UTC, though it doesn't say so
      at: epoch ? Date.parse(/Z$/i.test(epoch) ? epoch : `${epoch.replace(/(\.\d{3})\d+$/, "$1")}Z`) : NaN,
      motion: num(f, "MEAN_MOTION"),
      ecc: num(f, "ECCENTRICITY"),
      inc: num(f, "INCLINATION"),
      node: num(f, "RA_OF_ASC_NODE"),
      perigee: num(f, "ARG_OF_PERICENTER"),
      anomaly: num(f, "MEAN_ANOMALY"),
      drag: num(f, "BSTAR"),
    };
    return Object.values(e).every((x) => typeof x === "string" || Number.isFinite(x)) ? [e] : [];
  });
}
