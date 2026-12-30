// node --experimental-strip-types --test src/mpt1327.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { mergeTrunk, trunkFacts } from "./mpt1327.ts";

const report = (system: number, channels: number[]) => ({ system, channels, slots: 13, seconds: 1.5 });

test("the channels of a network add up, those of another one start afresh", () => {
  const first = mergeTrunk(undefined, report(4321, [121, 112]), 1000);
  assert.deepEqual(first, { system: 4321, channels: [112, 121], at: 1000 });
  const second = mergeTrunk(first, report(4321, [118, 121]), 2000);
  assert.deepEqual(second, { system: 4321, channels: [112, 118, 121], at: 2000 });
  assert.deepEqual(mergeTrunk(second, report(77, [9]), 3000).channels, [9]);
});

test("what a line says of a network", () => {
  assert.equal(trunkFacts({ system: 1, channels: [], at: 0 }), "no call while listening");
  assert.equal(trunkFacts({ system: 1, channels: [9], at: 0 }), "calls on channel 9");
  assert.equal(trunkFacts({ system: 1, channels: [112, 118], at: 0 }), "calls on channels 112, 118");
  assert.match(trunkFacts({ system: 1, channels: Array.from({ length: 20 }, (_, i) => i), at: 0 }), /10, 11…$/);
});
