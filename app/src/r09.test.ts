// node --experimental-strip-types --test src/r09.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { mergeTelegrams, telegramFacts, telegramName, transportFacts } from "./r09.ts";
import type { Telegram } from "./radio/protocol.ts";

const telegram = (over: Partial<Telegram>): Telegram => ({ at_s: 0.3, kind: "R09.16", point: 1204, line: 17, run: 3, destination: 42, delay_min: 2, priority: 1, ...over });

test("telegrams add up, the latest first, and one said twice counts once", () => {
  const first = mergeTelegrams(undefined, [telegram({}), telegram({ point: 3310, line: 5 })], 1000);
  assert.deepEqual([first.count, first.telegrams.map((t) => t.line)], [2, [5, 17]]);
  assert.equal(mergeTelegrams(first, [telegram({})], 3000).count, 2);
  const later = mergeTelegrams(first, [telegram({})], 60_000);
  assert.deepEqual([later.count, later.at, later.telegrams[0].at], [3, 60_000, 60_000]);
  const many = mergeTelegrams(undefined, Array.from({ length: 50 }, (_, i) => telegram({ point: i })), 0);
  assert.deepEqual([many.count, many.telegrams.length, many.telegrams[0].point], [50, 30, 49]);
});

test("what a line says of a vehicle", () => {
  const [t] = mergeTelegrams(undefined, [telegram({})], 0).telegrams;
  assert.equal(telegramName(t), "Line 17, destination 42");
  assert.deepEqual(telegramFacts(t), ["reporting point 1204", "run 3", "2 min late", "priority 1"]);
  assert.deepEqual(telegramFacts({ ...t, delay_min: -1, priority: 0 }), ["reporting point 1204", "run 3", "1 min early"]);
  // the short kind has the point only
  const short = { ...t, line: null, run: null, destination: null, priority: null, delay_min: 0 };
  assert.deepEqual([telegramName(short), telegramFacts(short)], ["Reporting point 1204", []]);
});

test("what a line says of a channel", () => {
  const h = mergeTelegrams(undefined, [telegram({}), telegram({ line: 5, point: 9 }), telegram({ line: 17, point: 8 })], 0);
  assert.equal(transportFacts(h), "3 telegrams, lines 5, 17");
  assert.equal(transportFacts(mergeTelegrams(undefined, [telegram({ line: null })], 0)), "1 telegram");
});
