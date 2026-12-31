import assert from "node:assert/strict";
import { test } from "node:test";
import { COLS, has, leads, neighbour, pagesOf, ROWS, textOf, type TeletextPage } from "./teletext.ts";

const WHITE = 7 << 21;

/** A page with the given rows, white unless a row says the colours of its characters. */
function page(number: number, rows: Record<number, string>, colours: Record<number, (col: number) => number> = {}, links: number[] = []): TeletextPage {
  const cells = new Uint32Array(COLS * ROWS).fill(WHITE | 0x20);
  for (const [r, text] of Object.entries(rows)) {
    [...text].forEach((c, i) => (cells[Number(r) * COLS + i] = ((colours[Number(r)]?.(i) ?? 7) << 21) | c.codePointAt(0)!));
  }
  return { number, sub: 0, at: NaN, boxed: false, links: [...links, 0, 0, 0, 0, 0, 0].slice(0, 6), cells };
}

test("pages come out of what the worker sends", () => {
  const [a, b] = [page(100, { 3: "one" }), page(888, { 21: "two" })];
  const cells = new Uint32Array([...a.cells, ...b.cells]);
  const got = pagesOf(cells, new Float64Array([100, 0, NaN, 0, 110, 0, 0, 0, 0, 100, 888, 2, 5_000_000, 1, 0, 0, 0, 0, 0, 0]));
  assert.deepEqual(got.map((p) => [p.number, p.sub, p.at, p.boxed]), [[100, 0, NaN, false], [888, 2, 5000, true]]);
  assert.deepEqual(got[0].links, [110, 0, 0, 0, 0, 100]);
  assert.equal(textOf(got[1], 21).trim(), "two");
});

test("numbers of pages that have come lead to them, other numbers don't", () => {
  const p = page(100, { 2: "News ......... 110  Sport 150-154", 4: "350 people, 12.150 votes, 110:3, 100", 6: "1500 or 15" });
  const known = new Set([100, 110, 150, 154, 200]);
  assert.deepEqual(leads(p, (n) => known.has(n)), [
    { page: 110, row: 2, col: 15, width: 3 },
    { page: 150, row: 2, col: 26, width: 3 },
    { page: 154, row: 2, col: 30, width: 3 },
  ]);
});

test("the coloured words of the last row lead where the page says", () => {
  const row = " News     Sport today   TV       Weather";
  const colour = (i: number) => (i < 9 ? 1 : i < 23 ? 2 : i < 31 ? 3 : 6);
  const p = page(100, { 24: row }, { 24: colour }, [110, 150, 0, 300]);
  assert.deepEqual(leads(p, () => false), [
    { page: 110, row: 24, col: 1, width: 4 },
    { page: 150, row: 24, col: 10, width: 11 },
    { page: 300, row: 24, col: 33, width: 7 },
  ]);
});

test("the pages around one, and past the last the first again", () => {
  const known = [300, 100, 110];
  assert.equal(neighbour(known, 100, 1), 110);
  assert.equal(neighbour(known, 200, -1), 110);
  assert.equal(neighbour(known, 300, 1), 100);
  assert.equal(neighbour(known, 100, -1), 300);
  assert.equal(neighbour([], 100, 1), 100);
});

test("mosaics and hidden answers are not read out", () => {
  const p = page(450, { 5: "answer" });
  p.cells[5 * COLS + 10] = WHITE | 0xe03f;
  assert.equal(has.concealed(p), false);
  for (let i = 0; i < 6; i++) p.cells[5 * COLS + i] |= 1 << 28;
  assert.equal(textOf(p, 5).trim(), "");
  assert.deepEqual([has.concealed(p), has.flash(p)], [true, false]);
});
