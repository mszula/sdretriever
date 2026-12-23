// node --experimental-strip-types --test src/clock.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { CLOCK_KEPT, clockPpm, clockReading, withReading } from "./clock.ts";
import type { DabReport, GsmReport } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;
const dab = { fibs_ok: 100 } as DabReport;
const gsm = { sch_ok: 6 } as GsmReport;

test("a decoded DAB ensemble or GSM cell gives the radio's clock error", () => {
  // a radio 12 ppm slow hears the ensemble on 223.936 MHz 2.7 kHz up
  const d = clockReading({ dab, gsm: null, freq_hz: 223.936e6 / (1 - 12e-6), channel_hz: 223.936e6 }, NOW)!;
  assert.equal(d.on, "dab");
  assert.ok(Math.abs(d.ppm + 12) < 1e-6, String(d.ppm));
  const g = clockReading({ dab: null, gsm, freq_hz: 952.8e6 / (1 + 3e-6), channel_hz: 952.8e6 }, NOW)!;
  assert.equal(g.on, "gsm");
  assert.ok(Math.abs(g.ppm - 3) < 1e-6, String(g.ppm));
  // nothing decoded, or no channel to measure against: nothing to say
  assert.equal(clockReading({ dab: { ...dab, fibs_ok: 0 }, gsm: null, freq_hz: 223.94e6, channel_hz: 223.936e6 }, NOW), null);
  assert.equal(clockReading({ dab: null, gsm: { ...gsm, sch_ok: 0 }, freq_hz: 952.81e6, channel_hz: 952.8e6 }, NOW), null);
  assert.equal(clockReading({ dab: null, gsm, freq_hz: 952.81e6, channel_hz: null }, NOW), null);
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
