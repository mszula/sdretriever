// node --experimental-strip-types --test src/nmea.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { checksumOk, NmeaParser } from "./nmea.ts";

// the textbook GGA/RMC pair (Bremen, 1994): 48°07.038' N, 11°31.000' E
const GGA = "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47";
const RMC = "$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A";

test("checksums", () => {
  assert.equal(checksumOk(GGA), true);
  assert.equal(checksumOk(RMC), true);
  assert.equal(checksumOk(GGA.replace("545.4", "545.5")), false);
  assert.equal(checksumOk("garbage at the wrong baud rate"), false);
});

test("GGA and RMC make a fix", () => {
  const p = new NmeaParser();
  const a = p.push(GGA, 1000);
  assert.ok(a);
  assert.ok(Math.abs(a.lat - (48 + 7.038 / 60)) < 1e-9);
  assert.ok(Math.abs(a.lon - (11 + 31 / 60)) < 1e-9);
  assert.equal(a.satellites, 8);
  assert.equal(a.hdop, 0.9);
  assert.equal(a.altitude, 545.4);
  assert.equal(a.accuracy, 4.5);
  const b = p.push(RMC, 1200);
  assert.ok(b);
  assert.equal(b.time, Date.UTC(1994, 2, 23, 12, 35, 19));
  assert.ok(Math.abs(b.speedKmh! - 22.4 * 1.852) < 1e-9);
  assert.equal(b.courseDeg, 84.4);
  assert.equal(p.good, 2);
});

test("no fix, a void RMC and southern/western hemispheres", () => {
  const p = new NmeaParser();
  // quality 0: no fix yet
  assert.equal(p.push("$GPGGA,123519,,,,,0,00,,,M,,M,,*6B", 0), null);
  // a void RMC, as receivers send before the first fix
  const voidRmc = "$GNRMC,092751.000,V,,,,,,,031226,,,N*5F";
  assert.equal(checksumOk(voidRmc), true);
  assert.equal(p.push(voidRmc, 1000), null);
  const sw = "$GNGGA,092751.000,3351.100,S,15112.500,W,1,05,1.4,10.0,M,0.0,M,,*42";
  assert.equal(checksumOk(sw), true);
  // an older void RMC (more than 3 s ago) does not hold back a new fix
  const f = p.push(sw, 5000);
  assert.ok(f && f.lat < 0 && f.lon < 0);
});
