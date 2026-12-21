// node --experimental-strip-types --test src/acars.test.ts
// The ACARS list of a visit: captures and monitors add to it, and nothing counts twice.
import assert from "node:assert/strict";
import { test } from "node:test";

import { ACARS_HZ, acarsLabel, acarsReg, addAcars } from "./acars.ts";
import type { AcarsMessage } from "./radio/protocol.ts";

const msg = (t: number, reg: string, text: string, flight: string | null = null, block_id = "1"): AcarsMessage => ({
  t,
  channel_hz: 131.725e6,
  down: true,
  acars: { mode: "2", reg, label: "H1", block_id, flight, msg_num: null, text, crc_ok: true },
});

test("aircraft are news once, and again when they name their flight", () => {
  const a = addAcars(undefined, [msg(1, ".G-ABCD", "ONE"), msg(4, ".G-ABCD", "TWO")], 1_000_000);
  assert.deepEqual(a.fresh, [{ reg: "G-ABCD", flight: null }]);
  assert.equal(a.heard.count, 2);
  const b = addAcars(a.heard, [msg(9, ".G-ABCD", "THREE", "BA0042"), msg(12, ".G-ABCD", "FOUR", "BA0042")], 1_000_000);
  assert.deepEqual(b.fresh, [{ reg: "G-ABCD", flight: "BA0042" }]);
  assert.deepEqual(b.heard.aircraft, [{ reg: "G-ABCD", flight: "BA0042", messages: 4, first: 1_001_000, last: 1_012_000 }]);
  // what was there stays as it was: the visit is saved from it
  assert.equal(a.heard.count, 2);
});

test("the same transmission heard by two radios counts once, a repeat later counts again", () => {
  const a = addAcars(undefined, [msg(1, ".G-ABCD", "ONE")], 1_000_000);
  const b = addAcars(a.heard, [msg(3, ".G-ABCD", "ONE")], 998_400);
  assert.equal(b.heard.count, 1);
  assert.equal(addAcars(b.heard, [msg(20, ".G-ABCD", "ONE")], 1_000_000).heard.count, 2);
});

test("a long session keeps the last hundred messages and every aircraft", () => {
  const many = Array.from({ length: 130 }, (_, i) => msg(i * 3, `.G-AA${String.fromCharCode(65 + (i % 26))}${String.fromCharCode(65 + Math.floor(i / 26))}`, `N${i}`));
  const { heard } = addAcars(undefined, many, 0);
  assert.equal(heard.count, 130);
  assert.equal(heard.messages.length, 100);
  assert.equal(heard.messages.at(-1)!.acars.text, "N129");
  assert.equal(heard.aircraft.length, 130);
});

test("a ground station calling everybody is a message, not an aircraft", () => {
  const { heard, fresh } = addAcars(undefined, [msg(1, ".......", "")], 0);
  assert.equal(acarsReg(heard.messages[0].acars), "");
  assert.deepEqual([heard.count, heard.aircraft.length, fresh.length], [1, 0, 0]);
});

test("the monitor's frequency is on the channels' raster, and unknown labels stay as they are", () => {
  assert.equal(ACARS_HZ % 25e3, 0);
  assert.equal(acarsLabel("QQ"), "takeoff report");
  assert.equal(acarsLabel("7Z"), "7Z");
});
