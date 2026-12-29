// node --experimental-strip-types --test src/navtex.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { addNavtex, isRescue, navtexStops, navtexSubject, nextTurn } from "./navtex.ts";
import type { NavtexSummary } from "./radio/protocol.ts";

type Sent = NavtexSummary["messages"][number];
const HOUR = 3_600_000;
const NOON = 1_796_212_800_000;
const sent = (m: Partial<Sent>): Sent => ({ hz: 518e3, id: "FA12", text: "LIGHT UNLIT", at_s: 10, last_s: 30, chars: 11, lost: 0, open: false, whole: true, ...m });
const summary = (...messages: Sent[]): NavtexSummary => ({ on_air: [], messages });

test("a radio that receives medium waves stays there, another one goes through short waves", () => {
  // one stream has both channels, off its middle, and the mirror image of neither on the other
  const [hz, ...more] = navtexStops({ minHz: 10e3, maxHz: 260e6, gap: [31e6, 60e6] });
  assert.deepEqual(more, []);
  for (const c of [490e3, 518e3]) for (const other of [490e3, 518e3]) assert.ok(Math.abs(c - hz) > 20e3 && Math.abs(c - hz) < 200e3 && Math.abs(2 * hz - other - c) > 5e3, `${c}, ${other}`);
  // one with an upconverter begins at 500 kHz, and has the channel in English
  assert.equal(navtexStops({ minHz: 0.5e6, maxHz: 1766e6 }).length, 1);
  const stops = navtexStops({ minHz: 1e6, maxHz: 6e9 });
  assert.equal(stops.length, 7);
  for (const c of [4209.5e3, 4210e3, 6314e3, 8416.5e3, 12_579e3, 16_806.5e3, 19_680.5e3, 22_376e3]) assert.ok(stops.some((s) => Math.abs(s - c) > 20e3 && Math.abs(s - c) < 200e3), String(c));
  assert.deepEqual(navtexStops({ minHz: 24e6, maxHz: 1766e6 }), []);
});

test("a message grows while it comes, and is one when it is sent again", () => {
  const half = addNavtex(undefined, summary(sent({ text: "LIGHT", chars: 5, last_s: 20, open: true, whole: false })), NOON);
  const all = addNavtex(half, summary(sent({})), NOON);
  assert.deepEqual(all.map((m) => [m.text, m.at, m.last, m.whole]), [["LIGHT UNLIT", NOON + 10_000, NOON + 30_000, true]]);
  // four hours later: worse, so the first copy stays, but it was heard now
  const again = addNavtex(all, summary(sent({ text: "L*GHT UNLIT", lost: 1 })), NOON + 4 * HOUR);
  assert.deepEqual(again.map((m) => [m.text, m.last]), [["LIGHT UNLIT", NOON + 4 * HOUR + 30_000]]);
  // the same name on the other channel is another station's
  assert.equal(addNavtex(again, summary(sent({ hz: 490e3 })), NOON).length, 2);
});

test("a name stands for another message after three days, and 00 every time", () => {
  const first = addNavtex(undefined, summary(sent({})), NOON);
  const next = addNavtex(first, summary(sent({ text: "WRECK MARKED" })), NOON + 80 * HOUR);
  assert.deepEqual(next.map((m) => m.text), ["WRECK MARKED", "LIGHT UNLIT"]);
  const urgent = addNavtex(undefined, summary(sent({ id: "FD00" })), NOON);
  assert.equal(addNavtex(urgent, summary(sent({ id: "FD00" })), NOON + 4 * HOUR).length, 2);
});

test("messages without a name are told apart by when they were heard", () => {
  const one = addNavtex(undefined, summary(sent({ id: null, whole: false })), NOON);
  assert.equal(addNavtex(one, summary(sent({ id: null, whole: false })), NOON).length, 1);
  assert.equal(addNavtex(one, summary(sent({ id: null, whole: false })), NOON + HOUR).length, 2);
});

test("a station's turn comes every four hours, by its letter", () => {
  const at = (id: string | null, hz = 518e3, now = NOON) => {
    const t = nextTurn({ hz, id }, now);
    return t === null ? null : new Date(t).toISOString().slice(11, 16);
  };
  assert.deepEqual([at("AA01"), at("BA01"), at("FE34"), at("XB02")], ["16:00", "12:10", "12:50", "15:50"]);
  assert.equal(at("FE34", 490e3, NOON + HOUR), "16:50");
  assert.deepEqual([at(null), at("YA01"), at("FA12", 8416.5e3)], [null, null, null]);
});

test("what the second letter says", () => {
  assert.deepEqual([navtexSubject("FA12"), navtexSubject("FH01"), navtexSubject("FI01"), navtexSubject(null)], ["navigational warning", "LORAN", null, null]);
  assert.ok(isRescue("FD01") && !isRescue("DA01") && !isRescue(null));
});
