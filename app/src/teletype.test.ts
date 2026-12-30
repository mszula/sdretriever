// node --experimental-strip-types --test src/teletype.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { RttyText } from "./radio/protocol.ts";
import { addTeletype, joinTeletype, lastWords } from "./teletype.ts";

const NOON = 1_796_212_800_000;
const HZ = 4583e3;
const sent = (text: string, more: Partial<RttyText> = {}): RttyText => ({ id: 1, baud: 50, shift_hz: 450, middle_hz: 1500, text, lost: 0, age_s: 5, open: true, ...more });

test("a text grows, and the next one goes above it", () => {
  assert.equal(addTeletype(undefined, sent("ZCZC"), HZ, NOON, NOON + 5_000), null);
  const some = addTeletype(undefined, sent("ZCZC 042 FORECAST"), HZ - 7, NOON, NOON + 5_000)!;
  const more = addTeletype(some, sent("ZCZC 042 FORECAST TIL SATURDAY", { lost: 1 }), HZ, NOON, NOON + 9_000)!;
  assert.deepEqual(more, [{ hz: HZ, text: "ZCZC 042 FORECAST TIL SATURDAY", at: NOON, last: NOON + 9_000, baud: 50, shift: 450, lost: 1 }]);
  const next = addTeletype(more, sent("ZCZC 043 BALTIC", { id: 2 }), HZ, NOON + 60_000, NOON + 65_000)!;
  assert.deepEqual(next.map((t) => t.text.slice(0, 8)), ["ZCZC 043", "ZCZC 042"]);
  // an older copy of the same text doesn't take its place
  assert.deepEqual(joinTeletype(next, some), next);
});

test("the end of a text on one line", () => {
  assert.equal(lastWords("WEST 5 TO 6,\nGUSTS 8"), "WEST 5 TO 6, GUSTS 8");
  assert.equal(lastWords("WEST 5 TO 6,\nGUSTS 8", 7), "…GUSTS 8");
});
