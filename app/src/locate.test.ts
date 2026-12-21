// node --experimental-strip-types --test src/locate.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { Sighting } from "./inventory.ts";
import { setLang } from "./i18n.ts";
import { compass, locate, offset } from "./locate.ts";

await setLang("pl");

const LAT0 = 52.2;
const LON0 = 21.0;
const KX = 111_320 * Math.cos((LAT0 * Math.PI) / 180);
const at = (x: number, y: number) => ({ lat: LAT0 + y / 110_540, lon: LON0 + x / KX });

// a repeatable "random": mulberry32 and Box-Muller
function rng(seed: number) {
  let a = seed;
  const u = () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  return () => Math.sqrt(-2 * Math.log(u() || 1e-12)) * Math.cos(2 * Math.PI * u());
}

/** Readings along a route from a transmitter at (tx, ty), with a few dB of scatter. */
function drive(route: [number, number][], tx: number, ty: number, noiseDb: number, seed = 1): Sighting[] {
  const g = rng(seed);
  return route.map(([x, y], k) => ({
    ...at(x, y),
    accuracy: 5,
    time: k * 60_000,
    peakDb: 70 - 30 * Math.log10(Math.max(Math.hypot(x - tx, y - ty), 15)) + noiseDb * g(),
  }));
}

/** A loop round a rectangle, a point every `every` metres. */
function loop(x0: number, y0: number, x1: number, y1: number, every: number): [number, number][] {
  const r: [number, number][] = [];
  for (let x = x0; x < x1; x += every) r.push([x, y0]);
  for (let y = y0; y < y1; y += every) r.push([x1, y]);
  for (let x = x1; x > x0; x -= every) r.push([x, y1]);
  for (let y = y1; y > y0; y -= every) r.push([x0, y]);
  return r;
}

/** Back and forth along parallel streets `gap` metres apart, a point every `every` metres. */
function streets(x0: number, y0: number, x1: number, y1: number, gap: number, every: number): [number, number][] {
  const r: [number, number][] = [];
  for (let y = y0, k = 0; y <= y1; y += gap, k++) {
    const row: [number, number][] = [];
    for (let x = x0; x <= x1; x += every) row.push([x, y]);
    r.push(...(k % 2 ? row.reverse() : row));
  }
  return r;
}

test("a transmitter among the driven streets is found to within a couple hundred metres", () => {
  for (const seed of [1, 2, 3, 4, 5, 6, 7]) {
    const e = locate(drive(streets(-200, -200, 1000, 700, 200, 100), 400, 250, 3, seed));
    assert.ok(e.ok, `seed ${seed}`);
    const err = offset(at(400, 250), e.at).m;
    assert.ok(err < 200, `seed ${seed}: off by ${err.toFixed(0)} m`);
    assert.equal(e.at.outside, false);
    assert.ok(e.at.radiusM > 30 && e.at.radiusM < 700, `radius ${e.at.radiusM.toFixed(0)} m`);
  }
});

test("a loop far round the transmitter hardly sees the strength change: no claim either way is fine, a wrong place is not", () => {
  // 450 to 750 m from it all the way round: about 7 dB of change under 3 dB of scatter
  for (const seed of [1, 2, 3, 4, 5, 6, 7]) {
    const e = locate(drive(loop(-200, -200, 1000, 700, 100), 400, 250, 3, seed));
    if (!e.ok) continue;
    assert.ok(e.at.outside || offset(at(400, 250), e.at).m < e.at.radiusM * 1.5, `seed ${seed}`);
  }
});

test("a transmitter beyond the places is pointed at", () => {
  // 1.5 km east of a 600 m patch: about 7 dB stronger on the near side
  for (const seed of [1, 2, 3]) {
    const e = locate(drive(loop(0, 0, 600, 600, 60), 1500, 300, 3, seed));
    assert.ok(e.ok, `seed ${seed}`);
    assert.ok(Math.abs(e.at.bearingDeg - 90) < 30, `seed ${seed}: bearing ${e.at.bearingDeg.toFixed(0)}°`);
  }
});

test("a transmitter too far for the patch to tell is never given a place", () => {
  // 6 km away the near side is only 1.4 dB stronger, under the readings' 3 dB scatter: at most a direction
  for (const seed of [1, 2, 3, 4, 5]) {
    const e = locate(drive(loop(0, 0, 600, 600, 60), 6000, 300, 3, seed));
    if (!e.ok) continue;
    assert.equal(e.at.outside, true, `seed ${seed}`);
    assert.ok(Math.abs(e.at.bearingDeg - 90) < 45, `seed ${seed}: bearing ${e.at.bearingDeg.toFixed(0)}°`);
  }
});

test("too little to go on", () => {
  // all readings at one spot: one place
  const home = Array.from({ length: 20 }, (_, k) => ({ ...at(k % 3, 0), accuracy: 8, time: k, peakDb: 20 + (k % 5) }));
  assert.deepEqual(locate(home), { ok: false, reason: "few", places: 1 });
  // three places, but within 100 m
  assert.equal((locate(drive([[0, 0], [50, 0], [100, 0]], 2000, 0, 0)) as { reason: string }).reason, "close");
  // spread out, same strength everywhere
  const flat = loop(0, 0, 800, 800, 200).map(([x, y], k) => ({ ...at(x, y), accuracy: 5, time: k, peakDb: 18 + (k % 3) }));
  assert.equal((locate(flat) as { reason: string }).reason, "flat");
  // a browser guess from an IP address is no position
  assert.equal((locate([{ ...at(0, 0), accuracy: 5000, time: 0, peakDb: 30 }]) as { reason: string }).reason, "few");
});

test("compass and offset", () => {
  assert.equal(compass(0), "północ");
  assert.equal(compass(359), "północ");
  assert.equal(compass(44), "północny wschód");
  assert.equal(compass(225), "południowy zachód");
  const o = offset(at(0, 0), at(300, 400));
  assert.ok(Math.abs(o.m - 500) < 1);
  assert.ok(Math.abs(o.deg - (Math.atan2(300, 400) * 180) / Math.PI) < 0.1);
});
