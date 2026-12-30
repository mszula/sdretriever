// node --experimental-strip-types --test src/tetrapol.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import type { TetrapolReport, TetrapolSystem } from "./radio/protocol.ts";
import { mergeTetrapol, tetrapolFacts } from "./tetrapol.ts";

const cell: TetrapolSystem = { cut_off: false, country: 250, network: 9, area: 21, base_network: 200, switch: 13, station: 42 };
const report = (system: TetrapolSystem | null, data = 70, speech = 0): TetrapolReport => ({ uhf: true, data, speech, frames: 74, system, freq_offset_hz: 0, seconds: 1.5 });

test("a cell keeps its name over captures that missed it", () => {
  const first = mergeTetrapol(undefined, report(null), 1);
  assert.deepEqual(first, { system: null, speech: false, at: 1 });
  const second = mergeTetrapol(first, report(cell), 2);
  assert.deepEqual(mergeTetrapol(second, report(null), 3), { system: cell, speech: false, at: 3 });
});

test("a cell cut off from its network keeps the network it had, another one does not take it", () => {
  const known = mergeTetrapol(undefined, report(cell), 1);
  const cut: TetrapolSystem = { ...cell, cut_off: true, country: null, network: null, area: null };
  assert.deepEqual(mergeTetrapol(known, report(cut), 2).system, { ...cell, cut_off: true });
  assert.deepEqual(mergeTetrapol(known, report({ ...cut, station: 7 }), 2).system, { ...cut, station: 7 });
});

test("what a line says of it", () => {
  assert.equal(tetrapolFacts({ system: cell, speech: false, at: 0 }), "network 9, area 21, cell 200-13-42");
  assert.equal(tetrapolFacts({ system: { ...cell, cut_off: true, network: null, area: null }, speech: false, at: 0 }), "cell 200-13-42");
  assert.equal(tetrapolFacts({ system: null, speech: true, at: 0 }), "a call");
  assert.equal(tetrapolFacts({ system: null, speech: false, at: 0 }), "");
});
