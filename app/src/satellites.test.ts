// node --experimental-strip-types --test src/satellites.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { GnssSatellite } from "./radio/protocol.ts";
import { GNSS_BANDS, gnssCaptures, gnssName, mergeGnss } from "./satellites.ts";

const band = (name: string) => GNSS_BANDS.find((b) => b.class === name)!;

test("a look holds every satellite of its band, whatever the radio", () => {
  const channels = Array.from({ length: 14 }, (_, i) => 1602e6 + (i - 7) * 562_500);
  for (const [rate, wide] of [[2.28e6, false], [4.56e6, true]] as const) {
    for (const name of ["gps", "beidou"]) {
      const [c, ...more] = gnssCaptures(band(name), rate, wide);
      assert.equal(more.length, 0);
      // dsp/src/gnss.rs asks for 1.05 MHz on both sides of the carrier
      assert.ok(Math.abs(c.centerHz - band(name).hz) < c.sampleRate / 2 - 1.05e6, name);
    }
    const captures = gnssCaptures(band("glonass"), rate, wide);
    assert.equal(captures.length, wide ? 1 : 5);
    // and for 0.55 MHz around each channel
    for (const hz of channels) assert.ok(captures.some((c) => Math.abs(c.centerHz - hz) < c.sampleRate / 2 - 0.55e6), `${hz}`);
  }
});

test("satellites are called by their system and number", () => {
  const name = (system: GnssSatellite["system"], prn: number) => gnssName({ system, prn, cn0_db: 40, offset_hz: 0 });
  assert.equal(name("gps", 12), "GPS 12");
  // results kept from before there were other systems
  assert.equal(name(undefined, 12), "GPS 12");
  assert.equal(name("sbas", 123), "EGNOS 123");
  assert.equal(name("sbas", 128), "SBAS 128");
  assert.equal(name("beidou", 21), "BeiDou 21");
  assert.equal(name("galileo", 5), "Galileo 5");
  assert.equal(name("glonass", -4), "Channel −4");
});

test("the captures of one look add up, and the next look starts over", () => {
  const sat = (prn: number, cn0_db: number): GnssSatellite => ({ system: "glonass", prn, cn0_db, offset_hz: 0 });
  const a = mergeGnss(undefined, { satellites: [sat(-4, 41)] }, 1000);
  const b = mergeGnss(a, { satellites: [sat(1, 45)] }, 3000);
  assert.deepEqual(b.satellites.map((s) => s.prn), [1, -4]);
  const c = mergeGnss(b, { satellites: [sat(2, 40)] }, 303_000);
  assert.deepEqual(c.satellites.map((s) => s.prn), [2]);
  assert.deepEqual(c.seen, ["R-4", "R1", "R2"]);
});
