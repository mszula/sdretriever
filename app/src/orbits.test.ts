// node --experimental-strip-types --test src/orbits.test.ts
// Orbits: the state against the report's own case and the passes against Skyfield.
import assert from "node:assert/strict";
import { test } from "node:test";

import { doppler, greenwich, lookFrom, motionOf, parseElements, passesOver, type Elements } from "./orbits.ts";

const HEAD = "OBJECT_NAME,OBJECT_ID,EPOCH,MEAN_MOTION,ECCENTRICITY,INCLINATION,RA_OF_ASC_NODE,ARG_OF_PERICENTER,MEAN_ANOMALY,EPHEMERIS_TYPE,CLASSIFICATION_TYPE,NORAD_CAT_ID,ELEMENT_SET_NO,REV_AT_EPOCH,BSTAR,MEAN_MOTION_DOT,MEAN_MOTION_DDOT";
const METEOR = "METEOR-M2 3,2023-091A,2026-12-30T08:09:48.686112,14.24059229,.00032872,98.5833,55.0276,334.3645,25.7370,0,U,57166,999,18243,.4938665E-5,-.32E-6,0";
const ISS = "ISS (ZARYA),1998-067A,2026-12-30T05:10:32.122848,15.50060364,.00064275,51.6326,49.8177,183.1613,176.9336,0,U,25544,999,60214,.17179874E-3,.9385E-4,0";
const [meteor, iss] = parseElements([HEAD, METEOR, ISS].join("\r\n"));

test("the state of the satellite in Spacetrack Report No. 3", () => {
  const at = Date.UTC(1980, 0, 1) + (275.98708465 - 1) * 86_400_000;
  const e: Elements = { id: 88888, name: "", at, motion: 16.05824518, ecc: 0.0086731, inc: 72.8435, node: 115.9689, perigee: 52.6988, anomaly: 110.5714, drag: 0.66816e-4 };
  const motion = motionOf(e)!;
  // the report counted in single precision
  const near = (a: number[], b: number[], by: number) => a.forEach((x, i) => assert.ok(Math.abs(x - b[i]) < by, `${a} for ${b}`));
  near(motion(at)!.r, [2328.97, -5995.22, 1719.97], 0.1);
  near(motion(at)!.v, [2.91207, -0.983415, -7.090817], 1e-3);
  near(motion(at + 360 * 60_000)!.r, [2456.107, -6071.939, 1222.897], 0.2);
  near(motion(at + 1440 * 60_000)!.r, [2742.551, -6079.671, -326.381], 0.6);
});

test("elements from CelesTrak's file, without what cannot be read", () => {
  assert.deepEqual(meteor, { id: 57166, name: "METEOR-M2 3", at: Date.UTC(2026, 11, 30, 8, 9, 48, 686), motion: 14.24059229, ecc: 0.00032872, inc: 98.5833, node: 55.0276, perigee: 334.3645, anomaly: 25.737, drag: 0.4938665e-5 });
  assert.equal(iss.id, 25544);
  assert.deepEqual(parseElements("No GP data found"), []);
  assert.deepEqual(parseElements(`${HEAD}\nX,2023-091A,,14.2,0,98,55,334,25,0,U,1,999,1,0,0,0\nhalf,a,line`), []);
});

test("an orbit this doesn't hold for is refused", () => {
  assert.equal(motionOf({ ...meteor, motion: 1.0027 }), null);
  assert.equal(motionOf({ ...meteor, ecc: 1.2 }), null);
});

test("passes over a made-up place as Skyfield has them", () => {
  const place = { lat: 51.5, lon: 0 };
  const [from, to] = [Date.UTC(2026, 11, 30, 12), Date.UTC(2026, 11, 31, 12)];
  // rise, top and set, ms; the highest elevation; the azimuths of the three
  const theirs = {
    meteor: [
      [1798655236614, 1798655619718, 1798656004235, 16.835, 109.32, 51.8, 354.58],
      [1798661110852, 1798661567793, 1798662029359, 78.685, 158.27, 72.25, 346.27],
      [1798667199692, 1798667601434, 1798668007597, 18.681, 209.51, 271.73, 334.11],
      [1798704945633, 1798705360943, 1798705772375, 20.85, 24.87, 89.55, 154.01],
      [1798710928290, 1798711388910, 1798711846048, 71.201, 13.18, 289.01, 204.67],
      [1798716955399, 1798717331992, 1798717708094, 15.48, 4.94, 309.48, 253.71],
    ],
    iss: [
      [1798675018998, 1798675335442, 1798675652239, 33.573, 226.64, 151.29, 76.18],
      [1798680800240, 1798681128239, 1798681455731, 85.782, 258.96, 171.62, 82.52],
      [1798686606657, 1798686934767, 1798687260888, 82.738, 278.45, 190.82, 103.03],
      [1798692411285, 1798692725275, 1798693036807, 30.4, 283.7, 210.17, 136.34],
    ],
  };
  for (const [e, want] of [[meteor, theirs.meteor], [iss, theirs.iss]] as const) {
    const mine = passesOver(place, e, from, to, 15);
    assert.equal(mine.length, want.length);
    mine.forEach((p, i) => {
      const [rise, top, set, el, ...az] = want[i];
      for (const [a, b] of [[p.rise, rise], [p.top, top], [p.set, set]]) assert.ok(Math.abs(a - b) < 1000, `${e.name} ${i}: ${a - b} ms`);
      assert.ok(Math.abs(p.el - el) < 0.02);
      // right overhead the azimuth turns by degrees a second
      [p.riseAz, p.topAz, p.setAz].forEach((a, k) => assert.ok(Math.abs(a - az[k]) < (k === 1 && el > 60 ? 6 : 0.1), `${a} for ${az[k]}`));
    });
  }
});

test("a pass that is on already is among them, one that is over isn't", () => {
  const place = { lat: 51.5, lon: 0 };
  const top = 1798661567793;
  const [on] = passesOver(place, meteor, top, top + 3_600_000);
  assert.ok(on.rise < top && Math.abs(on.rise - 1798661110852) < 1000);
  assert.deepEqual(passesOver(place, meteor, 1798662029359 + 2000, 1798662029359 + 3_600_000), []);
});

test("coming near raises a frequency and going away lowers it", () => {
  const look = lookFrom({ lat: 51.5, lon: 0 }, motionOf(meteor)!);
  const [coming, top, going] = [1798661210000, 1798661567793, 1798661930000].map((ms) => doppler(137.9e6, look(ms)!.away));
  assert.ok(coming > 2500 && coming < 3500 && going < -2500 && going > -3500 && Math.abs(top) < 60, `${coming} ${top} ${going}`);
});

test("Greenwich at the epoch J2000", () => {
  assert.ok(Math.abs((greenwich(Date.UTC(2000, 0, 1, 12)) * 180) / Math.PI - 280.4606) < 1e-3);
});
