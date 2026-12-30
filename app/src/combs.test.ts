// node --experimental-strip-types --test src/combs.test.ts
// A switching power supply's harmonics among signals: found when there are enough of them, and never in signals that only
// happen to be where they are.
import assert from "node:assert/strict";
import { test } from "node:test";

import { combOf, findComb, mayBeTooth, toothAt, toothOf } from "./combs.ts";
import type { Emitter } from "./inventory.ts";

/** Numbers that come the same every time. */
function rng(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

/** The teeth `from`..`to` of a supply at `hz`, some of them missed, each measured up to 30 kHz off, and `others` signals
 *  strewn between 30 and 240 MHz. */
function scan(r: () => number, hz: number, from: number, to: number, heard: number, others: number): number[] {
  const teeth = [];
  for (let n = from; n <= to; n++) if (r() < heard) teeth.push(n * hz + (r() - 0.5) * 60e3);
  return [...teeth, ...Array.from({ length: others }, () => 30e6 + r() * 210e6)];
}

test("a supply's harmonics are found among other signals", () => {
  const r = rng(7);
  for (const hz of [2.321e6, 2.05e6, 1.42e6, 3.1e6]) {
    const from = Math.ceil(95e6 / hz);
    const comb = findComb(scan(r, hz, from, Math.floor(170e6 / hz), 0.85, 60));
    assert.ok(comb && Math.abs(comb.hz - hz) < 1e3, `${hz}: ${JSON.stringify(comb)}`);
    assert.equal(toothAt(comb, (from + 3) * hz), from + 3);
    assert.equal(toothAt(comb, (from + 3.5) * hz), null);
    // far from what was heard nothing says so
    assert.equal(toothAt(comb, 3 * from * hz), null);
  }
});

test("signals strewn about, on a grid of channels or too few make no comb", () => {
  const r = rng(11);
  for (let i = 0; i < 40; i++) assert.equal(findComb(Array.from({ length: 120 }, () => 30e6 + r() * 210e6)), null);
  // stations on every 200 kHz from 87.6 MHz on
  assert.equal(findComb(Array.from({ length: 100 }, (_, i) => 87.6e6 + i * 200e3).filter(() => r() < 0.4)), null);
  assert.equal(findComb(scan(r, 2.321e6, 43, 50, 1, 0)), null);
  assert.equal(findComb([]), null);
});

test("only what a capture showed as noise of that width counts, and what a decoder read never does", () => {
  const emitter = (freq: number, e: Partial<Emitter> = {}, cls = "unknown", widthHz = 200e3) =>
    ({ freq, freqLo: freq - 100e3, freqHi: freq + 100e3, kind: "continuous", radios: ["hackrf"], identity: { class: cls, family: "unknown", freqHz: freq, widthHz }, ...e }) as Emitter;
  const all = Array.from({ length: 25 }, (_, i) => emitter((43 + i) * 2.321e6));
  const comb = combOf("hackrf", all);
  assert.deepEqual([comb?.from, comb?.to, comb?.heard, Math.round(comb!.hz)], [43, 67, 25, 2.321e6]);
  assert.equal(toothOf(comb, all[4]), 47);
  // the same ones again come from memory, another radio heard none of them
  assert.equal(combOf("hackrf", all), comb);
  assert.equal(combOf("rtlsdr", all), null);
  const at = 47 * 2.321e6;
  for (const no of [emitter(at, {}, "vor"), emitter(at, {}, "unknown", 12e3), emitter(at, {}, "ofdm", 1.5e6), emitter(at, { kind: "bursts" }), emitter(at, { label: "Mine" }), emitter(at, { identity: undefined })]) {
    assert.equal(mayBeTooth(no), false);
    assert.equal(toothOf(comb, no), null);
  }
  assert.equal(toothOf(comb, undefined), null);
});
