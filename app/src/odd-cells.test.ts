import assert from "node:assert/strict";
import test from "node:test";
import type { Identity } from "./inventory.ts";
import { oddCells, type HeardCell } from "./odd-cells.ts";
import { arfcnHz } from "./plmn.ts";

type Gsm = { lac?: number; neighbours?: number[]; offset?: number | null; info?: string[]; mnc?: string; id?: number };

const gsm = (channel: number, { lac = 7001, neighbours = [], offset = null, info = ["2", "3"], mnc = "01", id = channel }: Gsm = {}): HeardCell => ({
  key: `gsm ${channel}`,
  freq: arfcnHz(channel)!,
  identity: { gsm: { mcc: "001", mnc, lac, cell_id: id, neighbours, cell_channels: [channel], reselect_offset_db: offset, system_info: info } } as unknown as Identity,
});

const lte = (key: string, tac: number, sibs: number[], cell_id: number): HeardCell => ({
  key,
  freq: 800e6,
  identity: { lte: { cell: { sib1: { plmns: [{ mcc: "001", mnc: "01" }], tac, cell_id, sibs } } } } as unknown as Identity,
});

const around = [gsm(20, { neighbours: [30, 40] }), gsm(30, { neighbours: [20, 40, 600] }), gsm(40, { neighbours: [20, 30] })];
const odd = (cells: HeardCell[]) => Object.fromEntries(oddCells(cells));

test("cells that know one another are nothing to point out", () => {
  assert.deepEqual(odd(around), {});
  assert.deepEqual(odd([]), {});
});

test("a cell of its own area that names nobody and that nobody names", () => {
  assert.deepEqual(odd([...around, gsm(77, { lac: 9 })]), { "gsm 77": ["alone", "area", "unknown"] });
});

test("one difference is not enough", () => {
  assert.deepEqual(odd([gsm(77)]), {});
  assert.deepEqual(odd([...around, gsm(77, { neighbours: [20] })]), {});
  const holds = gsm(77, { offset: 126, neighbours: [20] });
  assert.deepEqual(odd([...around, gsm(50, { neighbours: [77] }), holds]), {});
  assert.deepEqual(odd([...around, holds]), { "gsm 77": ["holds", "unknown"] });
});

test("a list that has not been read says nothing", () => {
  assert.deepEqual(odd([gsm(77, { info: ["3"], offset: 126 })]), {});
  assert.deepEqual(odd([gsm(77, { info: ["2", "3"], offset: 126 })]), { "gsm 77": ["alone", "holds"] });
});

test("an offset that networks use for the cells they prefer", () => {
  assert.deepEqual(odd([gsm(77, { offset: 40 })]), {});
});

test("cells on 1800 MHz are looked for in lists of 1800 MHz", () => {
  // only one of the others names any cell there
  assert.deepEqual(odd([...around, gsm(700, { lac: 9, neighbours: [20] })]), {});
});

test("another network's cells don't count, nor the railway's", () => {
  assert.deepEqual(odd([...around, gsm(77, { mnc: "02", lac: 9, neighbours: [20] })]), {});
  assert.deepEqual(odd([...around, gsm(950, { lac: 9 })]), {});
});

test("an image of a cell that the radio made is not another cell", () => {
  assert.deepEqual(odd([...around, gsm(77, { id: 20, neighbours: [30, 40] })]), {});
});

test("an LTE cell in an area of its own that says nothing more after SIB1", () => {
  const net = [lte("a", 500, [3, 5], 1), lte("b", 500, [3, 5, 7], 2)];
  assert.deepEqual(odd([...net, lte("c", 9, [], 3)]), { c: ["alone", "area"] });
  // both pieces of its carrier
  assert.deepEqual(odd([...net, lte("c", 9, [], 3), lte("d", 9, [], 3)]), { c: ["alone", "area"], d: ["alone", "area"] });
  assert.deepEqual(odd([...net, lte("c", 9, [3], 3)]), {});
  assert.deepEqual(odd([...net, lte("c", 500, [], 3)]), {});
});
