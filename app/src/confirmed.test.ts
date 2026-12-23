// node --experimental-strip-types --test src/confirmed.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { carried, CONFIRMED_KEEP_MS, confirmedAt, outweighs, replaces } from "./confirmed.ts";
import { PULSES } from "./pulses.ts";
import type { Classification, IsmEvent } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;
const HOUR = 3_600_000;

const says = (cls: string, confidence: number): Classification => ({ class: cls, family: "data", confidence, evidence: [] });
const lora = { ...says("lora", 0.99), at: NOW - 60_000 };

test("a guess does not replace what a decoder read", () => {
  // a sensor's burst taken for speech, bare noise, and a packet too weak to read
  for (const c of [says("am_voice", 0.85), says("unknown", 0.2), says("lora", 0.9)]) assert.ok(outweighs(lora, c, NOW), c.class);
  // also hours later: the transmitter was just silent
  assert.ok(outweighs({ ...lora, at: NOW - 30 * HOUR }, says("am_voice", 0.85), NOW));
});

test("another decoder's answer does", () => {
  assert.ok(!outweighs(lora, says("wmbus", 0.99), NOW));
  assert.ok(!outweighs(lora, says("gsm", 0.95), NOW));
});

test("guesses do not outweigh each other this way", () => {
  assert.ok(!outweighs({ ...says("ofdm", 0.85), at: NOW }, says("ofdm_dvbt", 0.65), NOW));
  assert.equal(confirmedAt({ ...says("dmr", 0.9), at: NOW }), null);
});

test("captures that only kept the answer do not make it last for ever", () => {
  const kept = { ...lora, at: NOW - 60_000, confirmed: NOW - CONFIRMED_KEEP_MS - 1 };
  assert.ok(!outweighs(kept, says("am_voice", 0.85), NOW));
  assert.ok(outweighs({ ...kept, confirmed: NOW - CONFIRMED_KEEP_MS + 1 }, says("am_voice", 0.85), NOW));
});

test("a transmitter that no decoder knows is not confirmed by its bursts", () => {
  const heard = (model: string) => ({ ...says("ism_device", 0.99), at: NOW, ism: { devices: [{ message: { model } as IsmEvent }] } });
  assert.equal(confirmedAt(heard(PULSES)), null);
  assert.equal(confirmedAt(heard("Demo-Sensor")), NOW);
});

test("a raised recognition version judges the looks again, not what a decoder read", () => {
  const older = { ...lora, v: 22 };
  assert.ok(!replaces(older, says("am_voice", 0.85), NOW, 23));
  assert.ok(replaces(older, says("wmbus", 0.99), NOW, 23));
  // a guess from the older version gives way to any answer of this one
  assert.ok(replaces({ ...says("ofdm", 0.85), at: NOW - 60_000, v: 22 }, says("ofdm_dvbt", 0.5), NOW, 23));
  assert.ok(!replaces({ ...says("ofdm", 0.85), at: NOW - 60_000, v: 23 }, says("ofdm_dvbt", 0.5), NOW, 23));
  assert.ok(replaces(undefined, says("unknown", 0.2), NOW, 23));
});

test("what decoders read stays when another answer takes the place of the old one", () => {
  const gsm = { mcc: 1, mnc: 1, at: NOW - 9 * 86_400_000 };
  const vor = { ident: "ABC", at: NOW - 9 * 86_400_000 };
  // a cell read last week, now a guess: the name goes, the cell stays
  const cell = { ...says("gsm", 0.99), at: NOW - 9 * 86_400_000, v: 22, gsm };
  assert.ok(replaces(cell, says("unknown", 0.3), NOW, 23));
  assert.deepEqual(carried(cell, 23), { gsm });
  // under this version, whatever it was
  assert.deepEqual(carried({ ...says("ofdm", 0.8), at: NOW, v: 23, vor }, 23), { vor });
  // GPS satellites, and how clearly a cell was heard over the checks
  const gnss = { satellites: [], seen: [12, 25], at: NOW };
  const quality = [{ at: NOW, db: 14 }];
  assert.deepEqual(carried({ ...says("gps", 0.99), at: NOW, v: 23, gnss, quality }, 23), { gnss, quality });
  // under an older one that no decoder stood behind, only what listening heard
  const dmr = { sources: ["1"], at: NOW };
  assert.deepEqual(carried({ ...says("ofdm", 0.8), at: NOW, v: 22, vor, dmr }, 23), { dmr });
  assert.deepEqual(carried(undefined, 23), {});
});
