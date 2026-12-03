// NMEA 0183 from a GPS receiver: the fix (GGA: position, quality, satellites, HDOP, altitude) and the
// recommended minimum (RMC: valid or not, date, speed, course). Any talker (GP, GN, GL, GA, BD).

export type Fix = {
  lat: number;
  lon: number;
  /** Metres above mean sea level (GGA). */
  altitude?: number;
  satellites?: number;
  hdop?: number;
  /** Estimated horizontal accuracy, m: HDOP times a typical 5 m. */
  accuracy: number;
  /** ms since the epoch: the receiver's UTC time when it gave a date, else when the line came in. */
  time: number;
  speedKmh?: number;
  courseDeg?: number;
};

/** Whether the line's checksum (XOR of the characters between $ and *) holds. */
export function checksumOk(line: string): boolean {
  const m = /^\$([^*]+)\*([0-9A-Fa-f]{2})\s*$/.exec(line);
  if (!m) return false;
  let x = 0;
  for (const c of m[1]) x ^= c.charCodeAt(0);
  return x === parseInt(m[2], 16);
}

/** ddmm.mmmm / dddmm.mmmm with N/S/E/W to signed degrees. */
function coord(v: string, hemi: string, degDigits: number): number | null {
  if (!v || !hemi) return null;
  const deg = Number(v.slice(0, degDigits));
  const min = Number(v.slice(degDigits));
  if (!Number.isFinite(deg) || !Number.isFinite(min)) return null;
  const d = deg + min / 60;
  return hemi === "S" || hemi === "W" ? -d : d;
}

/** Keeps the latest GGA and RMC and gives a fix whenever both agree there is one. */
export class NmeaParser {
  private gga: { lat: number; lon: number; altitude?: number; satellites?: number; hdop?: number; at: number } | null = null;
  private rmc: { valid: boolean; time?: number; speedKmh?: number; courseDeg?: number; at: number } | null = null;
  /** Sentences with a good checksum so far (a wrong baud rate gives none). */
  good = 0;

  /** One line; returns a fix when this line completed one. */
  push(line: string, now = Date.now()): Fix | null {
    line = line.trim();
    if (!checksumOk(line)) return null;
    this.good++;
    const f = line.slice(1, line.indexOf("*")).split(",");
    const type = f[0].slice(2);
    if (type === "GGA") {
      const quality = Number(f[6]);
      const lat = coord(f[2], f[3], 2);
      const lon = coord(f[4], f[5], 3);
      if (!quality || lat === null || lon === null) {
        this.gga = null;
        return null;
      }
      this.gga = {
        lat,
        lon,
        satellites: f[7] ? Number(f[7]) : undefined,
        hdop: f[8] ? Number(f[8]) : undefined,
        altitude: f[9] ? Number(f[9]) : undefined,
        at: now,
      };
      return this.fix(now);
    }
    if (type === "RMC") {
      const valid = f[2] === "A";
      let time: number | undefined;
      if (f[1] && f[9] && f[9].length === 6) {
        const [hh, mm, ss] = [f[1].slice(0, 2), f[1].slice(2, 4), f[1].slice(4)].map(Number);
        const [dd, mo, yy] = [f[9].slice(0, 2), f[9].slice(2, 4), f[9].slice(4, 6)].map(Number);
        // two-digit year: 80–99 are the 1900s (GPS began in 1980)
        time = Date.UTC(yy >= 80 ? 1900 + yy : 2000 + yy, mo - 1, dd, hh, mm, 0) + ss * 1000;
      }
      this.rmc = {
        valid,
        time,
        speedKmh: f[7] ? Number(f[7]) * 1.852 : undefined,
        courseDeg: f[8] ? Number(f[8]) : undefined,
        at: now,
      };
      if (!valid) return null;
      // RMC alone carries a position too: use it when GGA is missing or stale
      const lat = coord(f[3], f[4], 2);
      const lon = coord(f[5], f[6], 3);
      if ((!this.gga || now - this.gga.at > 3000) && lat !== null && lon !== null) {
        return { lat, lon, accuracy: 25, time: time ?? now, speedKmh: this.rmc.speedKmh, courseDeg: this.rmc.courseDeg };
      }
      return this.fix(now);
    }
    return null;
  }

  private fix(now: number): Fix | null {
    const g = this.gga;
    if (!g) return null;
    const r = this.rmc && now - this.rmc.at < 3000 ? this.rmc : null;
    if (r && !r.valid) return null;
    return {
      lat: g.lat,
      lon: g.lon,
      altitude: g.altitude,
      satellites: g.satellites,
      hdop: g.hdop,
      accuracy: Math.max(2, (g.hdop ?? 5) * 5),
      time: r?.time ?? now,
      speedKmh: r?.speedKmh,
      courseDeg: r?.courseDeg,
    };
  }
}
