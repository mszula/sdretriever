// node --experimental-strip-types --test src/clock.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { CLOCK_KEPT, clockOwner, clockPpm, clockReading, ownedClocks, radioHz, trueHz, withReading } from "./clock.ts";
import type { DabReport, GsmReport, UmtsCell } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;
const dab = { fibs_ok: 100 } as DabReport;
const gsm = { sch_ok: 6 } as GsmReport;

test("a decoded DAB ensemble or GSM cell gives the radio's clock error", () => {
  // a radio 12 ppm slow hears the ensemble on 223.936 MHz 2.7 kHz up
  const d = clockReading({ umts: [], dab, gsm: null, freq_hz: 223.936e6 / (1 - 12e-6), channel_hz: 223.936e6 }, NOW)!;
  assert.equal(d.on, "dab");
  assert.ok(Math.abs(d.ppm + 12) < 1e-6, String(d.ppm));
  const g = clockReading({ umts: [], dab: null, gsm, freq_hz: 952.8e6 / (1 + 3e-6), channel_hz: 952.8e6 }, NOW)!;
  assert.equal(g.on, "gsm");
  assert.ok(Math.abs(g.ppm - 3) < 1e-6, String(g.ppm));
  // a 3G cell whose broadcast channel was read, where it is the only one in the target
  const umts = { blocks: 2 } as UmtsCell;
  const u = clockReading({ umts: [umts], dab: null, gsm: null, freq_hz: 2122.4e6 / (1 + 5e-6), channel_hz: 2122.4e6 }, NOW)!;
  assert.deepEqual([u.on, Math.round(u.ppm * 1e6) / 1e6], ["umts", 5]);
  assert.equal(clockReading({ umts: [{ ...umts, blocks: 0 }], dab: null, gsm: null, freq_hz: 2122.4e6, channel_hz: 2122.4e6 }, NOW), null);
  // nothing decoded, or no channel to measure against: nothing to say
  assert.equal(clockReading({ umts: [], dab: { ...dab, fibs_ok: 0 }, gsm: null, freq_hz: 223.94e6, channel_hz: 223.936e6 }, NOW), null);
  assert.equal(clockReading({ umts: [], dab: null, gsm: { ...gsm, sch_ok: 0 }, freq_hz: 952.81e6, channel_hz: 952.8e6 }, NOW), null);
  assert.equal(clockReading({ umts: [], dab: null, gsm, freq_hz: 952.81e6, channel_hz: null }, NOW), null);
});

test("a radio's readings are its own, whichever place in the pool it gets", () => {
  // made-up serials
  const a = clockOwner("hackrf", 0x1d50, 0x6089, "0000000000000000a06063c8234e925f");
  const b = clockOwner("hackrf", 0x1d50, 0x6089, "0000000000000000457863c82b7a3d1f");
  assert.equal(a, "hackrf/1d50:6089/0000000000000000a06063c8234e925f");
  assert.notEqual(a, b);
  // two sticks with the default serial, by their place among the identical ones
  const first = clockOwner("rtlsdr", 0x0bda, 0x2838, "00000001");
  const second = clockOwner("rtlsdr", 0x0bda, 0x2838, "00000001", 1);
  assert.equal(first, "rtlsdr/0bda:2838/00000001");
  assert.equal(second, "rtlsdr/0bda:2838/00000001#1");
  // those saved under "rtlsdr" and "rtlsdr-2" may be either stick's
  const r = [{ at: NOW, ppm: 31, on: "dab" as const }];
  assert.deepEqual(ownedClocks({ rtlsdr: r, "rtlsdr-2": r, [first]: r }), { [first]: r });
});

test("the clock error is the median of the latest readings", () => {
  assert.equal(clockPpm([]), null);
  let r = [-12.1, -11.8, 30, -12].reduce((l, ppm, i) => withReading(l, { at: NOW + i, ppm, on: "dab" }), [] as ReturnType<typeof withReading>);
  assert.equal(clockPpm(r), (-12 + -11.8) / 2);
  r = withReading(r, { at: NOW + 9, ppm: -12.2, on: "gsm" });
  assert.equal(clockPpm(r), -12);
  for (let i = 0; i < 20; i++) r = withReading(r, { at: NOW + 10 + i, ppm: 1, on: "gsm" });
  assert.equal(r.length, CLOCK_KEPT);
  assert.equal(clockPpm(r), 1);
});

test("a reading from a corrected radio is its whole error, not what is left over", () => {
  // the radio is 12 ppm slow and was tuned with 10 of them made up for: the cell comes in 2 ppm high
  const g = clockReading({ umts: [], dab: null, gsm, freq_hz: 952.8e6 * (1 - 10e-6) / (1 - 12e-6), channel_hz: 952.8e6 }, NOW, -10)!;
  assert.ok(Math.abs(g.ppm + 12) < 1e-6, String(g.ppm));
  // with all of it made up for, the cell is on its raster and the reading stays where it was
  const d = clockReading({ umts: [], dab, gsm: null, freq_hz: 223.936e6, channel_hz: 223.936e6 }, NOW, -12)!;
  assert.ok(Math.abs(d.ppm + 12) < 1e-9, String(d.ppm));
});

test("a radio off by e ppm is asked for f / (1 + e) and what it reports is multiplied back", () => {
  // 0 changes nothing, to the bit: RTL-SDR and HackRF traffic is compared with a record
  for (const hz of [0.1e6, 433.92e6, 1090e6, 5800.123456e6]) {
    assert.equal(radioHz(hz, 0), hz);
    assert.equal(trueHz(hz, 0), hz);
  }
  // a radio 20 ppm fast tunes 20 ppm high: asked for less, it lands on 1 GHz
  const asked = radioHz(1e9, 20);
  assert.ok(Math.abs(asked * (1 + 20e-6) - 1e9) < 1e-3, String(asked));
  assert.ok(Math.abs(trueHz(asked, 20) - 1e9) < 1e-3);
  assert.ok(Math.abs(1e9 - asked - 20e3) < 1, String(1e9 - asked));
});
