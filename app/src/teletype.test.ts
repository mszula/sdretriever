// node --experimental-strip-types --test src/teletype.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { WrittenText } from "./radio/protocol.ts";
import { addTeletype, joinTeletype, kindOf, lastWords, wordsAMinute } from "./teletype.ts";

const NOON = 1_796_212_800_000;
const HZ = 4583e3;
const sent = (text: string, more: Partial<WrittenText> = {}): WrittenText => ({ id: 1, kind: "rtty", baud: 50, shift_hz: 450, middle_hz: 1500, text, lost: 0, age_s: 5, open: true, ...more });

test("a text grows, and the next one goes above it", () => {
  assert.equal(addTeletype(undefined, sent("ZCZC"), HZ, NOON, NOON + 5_000), undefined);
  const some = addTeletype(undefined, sent("ZCZC 042 FORECAST"), HZ - 7, NOON, NOON + 5_000)!;
  const more = addTeletype(some, sent("ZCZC 042 FORECAST TIL SATURDAY", { lost: 1 }), HZ, NOON, NOON + 9_000)!;
  assert.deepEqual(more, [{ hz: HZ, text: "ZCZC 042 FORECAST TIL SATURDAY", at: NOON, last: NOON + 9_000, baud: 50, shift: 450, lost: 1 }]);
  const next = addTeletype(more, sent("ZCZC 043 BALTIC", { id: 2 }), HZ, NOON + 60_000, NOON + 65_000)!;
  assert.deepEqual(next.map((t) => t.text.slice(0, 8)), ["ZCZC 043", "ZCZC 042"]);
  // an older copy of the same text doesn't take its place
  assert.deepEqual(joinTeletype(next, some), next);
});

test("a station in Morse drifts, and stays the same one", () => {
  const morse = (text: string, id = 1) => sent(text, { id, kind: "morse", baud: 16.7, shift_hz: 0 });
  const one = addTeletype(undefined, morse("CQ CQ DE Q0TEST"), 14_023_454, NOON, NOON + 5_000);
  const two = addTeletype(one, morse("CQ CQ DE Q0TEST Q0TEST"), 14_023_457, NOON, NOON + 9_000);
  const other = addTeletype(two, morse("Q1TEST DE Q2TEST", 2), 14_023_500, NOON, NOON + 9_000);
  assert.deepEqual(other?.map((t) => [t.kind, t.hz, t.text]), [["morse", 14_023_450, "CQ CQ DE Q0TEST Q0TEST"], ["morse", 14_023_500, "Q1TEST DE Q2TEST"]]);
  assert.equal(wordsAMinute(16.7), 20);
});

test("stations that call each other by themselves are at the dial", () => {
  const ale = (text: string) => sent(text, { kind: "ale", baud: 125, shift_hz: 250, middle_hz: 31.25 });
  const one = addTeletype(undefined, ale("THIS IS Q0TEST"), 14_109_031, NOON, NOON + 5_000);
  const two = addTeletype(one, ale("THIS IS Q0TEST\nTO Q0TEST, THIS IS Q1TEST"), 14_108_969, NOON, NOON + 9_000);
  assert.deepEqual(two?.map((t) => [kindOf(t), t.hz, t.text.split("\n").length]), [["ALE", 14_109_000, 2]]);
});

test("a programme of texts is at the station's carrier", () => {
  const part = (text: string, id: number, baud: number, at: number) => ({ text: sent(text, { id, kind: "mfsk", baud, shift_hz: 0 }), at });
  const parts = [part("This is a sample", 1, 31.25, NOON), part("And this is faster", 2, 62.5, NOON + 60_000), part("And as fast as it gets", 3, 125, NOON + 90_000)];
  const all = parts.reduce<ReturnType<typeof joinTeletype>>((all, p) => addTeletype(all, p.text, 15_770_012, p.at, p.at + 9_000), []);
  assert.deepEqual(all.map((t) => [kindOf(t), t.hz]), [["MFSK128", 15_770_000], ["MFSK64", 15_770_000], ["MFSK32", 15_770_000]]);
  assert.equal(kindOf({ kind: "mfsk", baud: 15.625 }), "MFSK16");
});

test("the end of a text on one line", () => {
  assert.equal(lastWords(sent("WEST 5 TO 6,\nGUSTS 8")), "WEST 5 TO 6, GUSTS 8");
  assert.equal(lastWords(sent("WEST 5 TO 6,\nGUSTS 8"), 7), "…GUSTS 8");
  assert.equal(lastWords(sent("THIS IS Q0TEST\nTO Q0TEST, THIS IS Q1TEST", { kind: "ale" })), "TO Q0TEST, THIS IS Q1TEST");
});
