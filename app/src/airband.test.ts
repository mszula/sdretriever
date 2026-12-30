// node --experimental-strip-types --test src/airband.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { addAir, AIRBAND, AIRBAND_STREAM, airSettings, joinAir, skipAir, type AirChannel } from "./airband.ts";
import { RADIO_KINDS, RADIOS } from "./radio/radios.ts";

const spoke = (hz: number, seconds = 3, steady = false) => ({ hz, seconds, db: 20, steady });

test("the stream holds the whole band, its middle between two channels", () => {
  const { fs, centerHz } = AIRBAND_STREAM;
  assert.ok(centerHz - fs / 2 < AIRBAND.loHz && centerHz + fs / 2 > AIRBAND.hiHz);
  const step = 25_000 / 3;
  const off = Math.abs(centerHz / step - Math.round(centerHz / step)) * step;
  // as far as a voice reaches, and the drift of a cheap clock
  assert.ok(off > 3.9e3, `${off}`);
  assert.deepEqual(RADIO_KINDS.filter((k) => !RADIOS[k].file && RADIOS[k].features.has("airband")), ["hackrf"]);
});

test("channels add up, by frequency", () => {
  let c = addAir([], [spoke(121.7e6), spoke(119.1e6, 45, true)], 1000);
  c = addAir(c, [spoke(121.7e6, 2)], 5000);
  assert.deepEqual(c, [
    { hz: 119.1e6, count: 1, seconds: 45, db: 20, steady: true, first: 1000, last: 1000 },
    { hz: 121.7e6, count: 2, seconds: 5, db: 20, first: 1000, last: 5000 },
  ]);
});

test("a skipped channel stays skipped through what is heard on it", () => {
  let c = skipAir(addAir([], [spoke(121.7e6)], 1000), 121.7e6, 2000);
  c = skipAir(c, 118.5e6, 2000);
  c = addAir(c, [spoke(121.7e6)], 3000);
  assert.deepEqual(c.map((x) => [x.hz, x.count, x.skip]), [[118.5e6, 0, true], [121.7e6, 2, true]]);
  assert.deepEqual(airSettings(c).skip, [118.5e6, 121.7e6]);
});

test("a copy adds channels and changes no choice made here", () => {
  const at = (hz: number, last: number, more: Partial<AirChannel> = {}): AirChannel => ({ hz, count: 1, seconds: 3, db: 20, first: 10, last, ...more });
  const joined = joinAir([at(121.7e6, 50), at(120e6, 60, { skip: true })], [at(121.7e6, 90, { skip: true, count: 4, first: 5 }), at(120e6, 80), at(119e6, 70)]);
  assert.deepEqual(joined, [at(119e6, 70), at(120e6, 80, { skip: true }), at(121.7e6, 90, { count: 4, first: 5 })]);
});
