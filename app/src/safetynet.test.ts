// node --experimental-strip-types --test src/safetynet.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { SafetyArea, SafetynetSummary } from "./radio/protocol.ts";
import { addSafetynet, areaName, isUrgent, oceanOf, safetyKind, safetynetStops } from "./safetynet.ts";

type Sent = SafetynetSummary["messages"][number];
const HOUR = 3_600_000;
const NOON = 1_796_212_800_000;
const sent = (m: Partial<Sent>): Sent => ({ hz: 1541.45e6, region: 1, id: 700, kind: "warning", priority: 1, area: { shape: "navarea", number: 2 }, text: "BUOY ADRIFT", at_s: 10, last_s: 30, whole: true, ...m });
const summary = (...messages: Sent[]): SafetynetSummary => ({ on_air: [], messages });

test("a monitor looks at the channels in turn, where the radio reaches them", () => {
  const stops = safetynetStops({ minHz: 24e6, maxHz: 1766e6 });
  // every channel is in one stream of 2 MHz, and off its middle
  for (const c of [1537.1e6, 1537.7e6, 1541.45e6]) assert.ok(stops.some((s) => Math.abs(s - c) > 100e3 && Math.abs(s - c) < 800e3), String(c));
  assert.equal(stops.length, 2);
  assert.deepEqual(safetynetStops({ minHz: 0.5e6, maxHz: 260e6 }), []);
});

test("a message grows as its pieces come, and is one when it is sent again", () => {
  const half = addSafetynet(undefined, summary(sent({ text: "BUOY […]", last_s: 20, whole: false })), NOON);
  const all = addSafetynet(half, summary(sent({})), NOON);
  assert.deepEqual(all.map((m) => [m.text, m.at, m.last, m.whole]), [["BUOY ADRIFT", NOON + 10_000, NOON + 30_000, true]]);
  // twelve hours later, a part of it only
  const again = addSafetynet(all, summary(sent({ text: "[…] ADRIFT AND SO ON", whole: false })), NOON + 12 * HOUR);
  assert.deepEqual(again.map((m) => [m.text, m.at, m.last]), [["BUOY ADRIFT", NOON + 10_000, NOON + 12 * HOUR + 30_000]]);
  // another satellite counts its own, and a number comes back after days
  assert.equal(addSafetynet(again, summary(sent({ region: 3 })), NOON).length, 2);
  assert.equal(addSafetynet(again, summary(sent({})), NOON + 90 * HOUR).length, 2);
});

test("which ships a message is for", () => {
  const name = (area: SafetyArea | null, kind: Sent["kind"] = "warning") => areaName({ kind, area });
  assert.equal(name({ shape: "navarea", number: 19 }), "Sea area XIX");
  assert.equal(name({ shape: "coast", number: 1, coast: "C", subject: "B" }), "Sea area I, coast C");
  assert.equal(name({ shape: "circle", lat: -26, lon: -54, nm: 70 }), "Within 70 nautical miles of 26°S 54°W");
  // 60N010W30025, the manual's example, and one across the date line
  assert.equal(name({ shape: "rectangle", lat: 60, lon: -10, north: 30, east: 25 }), "From 60°N 10°W to 90°N 15°E");
  assert.equal(name({ shape: "rectangle", lat: -10, lon: 170, north: 20, east: 30 }), "From 10°S 170°E to 10°N 160°W");
  assert.deepEqual([name(null, "general"), name(null)], ["All ships", "Ships in an area"]);
});

test("what a message is", () => {
  const coast = { shape: "coast", number: 1, coast: "C", subject: "B" } as const;
  assert.deepEqual([safetyKind({ kind: "distress", area: null }), safetyKind({ kind: "warning", area: coast }), safetyKind({ kind: "warning", area: null })], ["distress alert", "weather warning", null]);
  assert.ok(isUrgent({ kind: "rescue", priority: 1 }) && isUrgent({ kind: "general", priority: 3 }) && !isUrgent({ kind: "warning", priority: 2 }));
  assert.deepEqual([oceanOf(3), oceanOf(null)], ["Indian Ocean", null]);
});
