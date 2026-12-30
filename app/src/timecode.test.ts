// node --experimental-strip-types --test src/timecode.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { TimecodeSummary } from "./radio/protocol.ts";
import { RADIO_KINDS, RADIOS } from "./radio/radios.ts";
import { reaches } from "./radio/spec.ts";
import { addTimecode, stationClock, stationKey, TIMECODE_HZ, timecodeTuning, wwvReading } from "./timecode.ts";

type Station = TimecodeSummary["stations"][number];
const NOON = 1_796_212_800_000;
const station = (s: Partial<Station>): Station => ({ id: "DCF77", hz: 77.5e3, count: 1, at_s: 62, unix_s: NOON / 1000, offset_min: 60, summer: false, change: false, leap: false, dut1_ms: null, ...s });
const summary = (...stations: Station[]): TimecodeSummary => ({ stations, beats: [] });

test("one stream has every station, also of the narrowest radio", () => {
  const hz = timecodeTuning({ minHz: 10e3, maxHz: 260e6, gap: [31e6, 60e6] });
  // 432 kS/s, of which the decoder takes 0.46 to each side; nothing in the middle, where the DC spike is
  for (const s of TIMECODE_HZ) assert.ok(Math.abs(s - hz) < 0.46 * 432e3 && Math.abs(s - hz) > 20e3, String(s));
  // nor where the image of another station falls
  for (const s of TIMECODE_HZ) for (const other of TIMECODE_HZ) assert.ok(Math.abs(2 * hz - other - s) > 5e3, `${other} on ${s}`);
  // nor that of a broadcaster of long waves: Europe, Africa and Asia have a channel every 9 kHz from 153 to 279 kHz
  for (const s of TIMECODE_HZ) for (let b = 153e3; b <= 279e3; b += 9e3) assert.ok(Math.abs(2 * hz - b - s) > 2.4e3, `${b} on ${s}`);
  // a recording is tuned inside its band
  assert.equal(timecodeTuning({ minHz: 0, maxHz: 150e3 }), 150e3);
});

test("no radio that begins above long waves offers it", () => {
  const offers = RADIO_KINDS.filter((k) => (RADIOS[k].features as ReadonlySet<string>).has("timecode"));
  assert.deepEqual(offers, ["hackrf", "airspyhf", "recording"]);
  // HackRF One and Pro
  assert.ok(!TIMECODE_HZ.some((hz) => reaches({ minHz: 1e6, maxHz: 6e9 }, hz)));
  assert.deepEqual(TIMECODE_HZ.filter((hz) => reaches({ minHz: 100e3, maxHz: 6e9 }, hz)), [129.1e3, 135.6e3, 139e3, 162e3, 225e3]);
});

test("a station's latest time takes the place of the one before", () => {
  const first = addTimecode(undefined, summary(station({}), station({ id: "JJY", hz: 60e3 }), station({ id: "JJY", hz: 40e3 })), NOON);
  assert.deepEqual(first.map(stationKey), ["JJY|40000", "JJY|60000", "DCF77|77500"]);
  const then = addTimecode(first, summary(station({ at_s: 3, unix_s: NOON / 1000 + 600, summer: true })), NOON + 600_000);
  assert.equal(then.length, 3);
  assert.deepEqual([then[2].unix_s, then[2].last, then[2].summer], [NOON / 1000 + 600, NOON + 603_000, true]);
});

test("WWV is on its own frequency, wherever the receiver is within it", () => {
  const time = { id: "WWVH" as const, unix_s: NOON / 1000, age_s: 0.4, summer: true, change: false, leap: false, dut1_ms: -100 };
  const { age_s: _, ...said } = time;
  assert.deepEqual(wwvReading(time, 10_001_000), { ...said, hz: 10e6, offset_min: 0 });
  assert.deepEqual([wwvReading({ ...time, id: null }, 25e6).id, wwvReading(time, 5.02e6).hz], ["WWV/WWVH", 5.02e6]);
});

test("the clock is the station's own, wherever the listener is", () => {
  assert.equal(stationClock(station({})), "2 Dec 2026, 13:00:00");
  assert.equal(stationClock(station({}), 0.998), stationClock(station({}), 1.002));
  assert.equal(stationClock(station({ offset_min: 540 }), 61.9), "2 Dec 2026, 21:01:01");
});
