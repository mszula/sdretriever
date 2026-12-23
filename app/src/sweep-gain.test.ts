// node --experimental-strip-types --test src/sweep-gain.test.ts
// Automatic gain of HackRF's sweep against a made-up band: noise, and transmitters of a given level in some steps.
import assert from "node:assert/strict";
import { test } from "node:test";

import { REF_GAIN, SweepGain, splitSweepGain } from "./radio/sweep-gain.ts";

/** RMS (int8 levels) of each step at 52 dB → what the converter would show at `gain`. */
function levels(at52: number[], gain: number): Float32Array {
  const out = new Float32Array(at52.length * 2);
  at52.forEach((v, k) => {
    const rms = Number.isNaN(v) ? NaN : v * 10 ** ((gain - 52) / 20);
    out[2 * k] = Math.min(rms, 90);
    // noise-like: about 0.2% of samples past the rails at 41 RMS
    out[2 * k + 1] = Number.isNaN(v) ? NaN : rms > 41 ? Math.min(0.9, (rms - 41) / 60 + 0.003) : 0;
  });
  return out;
}

const total = (g: { lna: number; vga: number }) => g.lna + g.vga;

let t = 0;

/** Rows, and visits at the lower gains as the worker makes them. */
function run(g: SweepGain, at52: number[], rows: number) {
  let visits = 0;
  let changes = 0;
  for (let i = 0; i < rows; i++) {
    t += 1000;
    const r = g.row(levels(at52, total(g.gains(0))), t);
    if (r.changed) {
      changes++;
      continue;
    }
    for (let n = 0, tier = g.due(); tier; tier = g.due(), n++) {
      visits++;
      g.visited(tier, levels(at52, total(g.gains(tier))), t);
      assert.ok(n < 20, "the visits end");
    }
  }
  return { visits, changes };
}

test("LNA and VGA steps the radio takes, the old default at 52 dB", () => {
  assert.deepEqual(splitSweepGain(REF_GAIN), { lna: 32, vga: 20 });
  for (let t = 0; t <= 72; t += 2) {
    const { lna, vga } = splitSweepGain(t);
    assert.equal(lna % 8, 0);
    assert.equal(vga % 2, 0);
    assert.ok(lna <= 32 && vga >= 0 && Math.abs(lna + vga - t) <= 4, `${t}: ${lna} + ${vga}`);
  }
});

test("a Pro's LNA has three gains: only those, counted as they are", () => {
  const lna = [0, 17, 33];
  for (let t = 0; t <= 72; t += 2) {
    const g = splitSweepGain(t, lna);
    assert.ok(lna.includes(g.lna) && g.vga % 2 === 0, `${t}: ${g.lna} + ${g.vga}`);
    assert.ok(Math.abs(total(g) - t) <= 1, `${t}: ${g.lna} + ${g.vga}`);
  }
  const g = new SweepGain(20, false, lna);
  assert.deepEqual([0, 1, 2, 3].map((tier) => [g.gains(tier).lna, g.gains(tier).vga]), [[33, 18], [17, 22], [17, 10], [17, 0]]);
  assert.deepEqual([0, 1, 2, 3].map((tier) => g.offsetDb(tier)), [-1, -13, -25, -35]);
});

test("quiet band: up until the noise shows, then it stays", () => {
  const g = new SweepGain(300, false);
  const { visits, changes } = run(g, Array(300).fill(0.9), 30);
  assert.equal(visits, 0);
  assert.ok(changes <= 2, `${changes} changes`);
  assert.ok(g.high >= 58 && g.high <= 64, `${g.high} dB`);
  assert.equal(g.tiers().some((x) => x), false);
});

test("with the input amplifier the noise is there already", () => {
  const g = new SweepGain(300, true);
  run(g, Array(300).fill(0.9 * 10 ** (11 / 20)), 30);
  assert.ok(g.high >= 46 && g.high <= 54, `${g.high} dB`);
});

test("strong transmitters: each at a gain it fits, the rest at the usual one", () => {
  const band = Array(300).fill(0.9);
  band[5] = 900; // FM next door
  band[23] = 25;
  band[40] = 8; // strong, but fits
  const g = new SweepGain(300, false);
  run(g, band, 40);
  assert.ok(g.high >= 58, `the rest is not deafened: ${g.high} dB`);
  assert.deepEqual([...g.loud.keys()].sort((a, b) => a - b), [5, 23]);
  for (const [k, { tier }] of g.loud) {
    const at = levels(band, total(g.gains(tier)));
    assert.ok(at[2 * k + 1] <= 0.002, `step ${k} clips at its gain`);
    assert.ok(at[2 * k] > 8, `step ${k} sinks at its gain: rms ${at[2 * k]}`);
  }
  assert.equal(g.loud.get(23)!.tier, 1);
  const before = g.tiers();
  run(g, band, 60);
  assert.deepEqual(g.tiers(), before);
});

test("a few rows between visits", () => {
  const band = Array(300).fill(2.5);
  band[5] = 60;
  const g = new SweepGain(300, false);
  run(g, band, 5);
  const { visits } = run(g, band, 90);
  assert.ok(visits >= 29 && visits <= 31, `${visits} in 90 s`);
});

test("a transmitter that went quiet goes back up, one gain at a time", () => {
  const band = Array(300).fill(2.5);
  band[5] = 900;
  const g = new SweepGain(300, false);
  run(g, band, 5);
  assert.ok(g.loud.get(5)!.tier >= 2);
  band[5] = 2.5;
  run(g, band, 200);
  assert.equal(g.loud.size, 0);
});

test("a burst that passed: the step comes back", () => {
  const quiet = Array(300).fill(2.5);
  const g = new SweepGain(300, false);
  run(g, quiet.map((v, k) => (k === 120 ? 60 : v)), 1);
  assert.ok(g.loud.has(120));
  run(g, quiet, 20);
  assert.ok(g.loud.has(120), "not at once: it may come again");
  run(g, quiet, 20);
  assert.equal(g.loud.size, 0);
});

test("a narrow range full of strong signals: the usual gain goes down and stays", () => {
  const g = new SweepGain(2, false);
  run(g, [100, 80], 20);
  assert.equal(g.high, 44, "just enough");
  assert.equal(g.loud.size, 0);
  const before = g.high;
  run(g, [100, 80], 40);
  assert.equal(g.high, before, "no see-saw");
});

test("steps left out of the sweep count for nothing", () => {
  const g = new SweepGain(300, false);
  const band: number[] = Array(300).fill(NaN);
  for (let k = 0; k < 10; k++) band[k] = 0.9;
  run(g, band, 20);
  assert.ok(g.high >= 58);
  assert.equal(g.loud.size, 0);
});

test("loud steps left out of the sweep do not hold it up", () => {
  const g = new SweepGain(300, false);
  const band: number[] = Array(300).fill(2.5);
  band[5] = 60;
  run(g, band, 3);
  assert.equal(g.due(), 0);
  g.restart();
  assert.equal(g.due(), 1);
  g.swept[5] = 0;
  assert.equal(g.due(), 0);
  assert.deepEqual(g.stepsAt(1), []);
});
