// node --experimental-strip-types --test src/dsc.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { joinVisits, readCopy } from "./copy.ts";
import { addDsc, DSC_HZ, dscBand, dscFacts, isDistress, joinDsc, mergeDsc, station } from "./dsc.ts";
import { mergePackets, packetFacts } from "./packet.ts";
import type { DscCall, Packet } from "./radio/protocol.ts";
import type { Visit } from "./visits.ts";

const NOW = 1_796_550_000_000;

const call = (from: string, to: string | null, format: number, category: number | null, channel: number | null, at_s = 0.5): DscCall => ({
  at_s, format, category, from, to, distress_of: null, nature: null, telecommand: 100, telecommand2: 126, channel, eos: 117,
});

test("the same call again moves its time, another one joins it", () => {
  const first = mergeDsc(undefined, { calls: [call("261999901", "211999902", 120, 100, 72)], seconds: 1.5 }, NOW - 20_000);
  assert.equal(first.calls[0].seen, NOW - 21_000);
  const next = mergeDsc(first, { calls: [call("261999901", "211999902", 120, 100, 72), call("002619999", null, 116, 108, 16, 1.0)], seconds: 1.5 }, NOW);
  assert.deepEqual(next.calls.map((c) => [c.from, c.count]), [["002619999", 1], ["261999901", 2]]);
});

test("a call in words: whom, how urgent, which channel", () => {
  assert.deepEqual(dscFacts(call("261999901", "211999902", 120, 100, 72)), ["→ 211999902", "channel 72"]);
  assert.deepEqual(dscFacts(call("002619999", null, 116, 108, 16)), ["all ships", "safety", "channel 16"]);
  assert.deepEqual(dscFacts(call("261999903", null, 112, null, null)), ["distress alert"]);
  const lost = { ...call("261999903", null, 112, null, null), lat: -10.5, lon: -120.25, utc: "14:05" };
  assert.deepEqual(dscFacts(lost, { lat: -10.5, lon: -120.35 }), ["distress alert", "10°30′ S, 120°15′ W at 14:05 UTC", "11 km east of you"]);
  // a coast station's answer to it, with a ship that does not know the time
  assert.deepEqual(dscFacts({ ...call("002619999", null, 116, 112, null), distress_of: "261999903", lat: 10.0166667, lon: 0 }), [
    "all ships",
    "distress",
    "ship in distress: 261999903",
    "10°01′ N, 0°00′ E",
  ]);
  assert.equal(station("002619999"), "coast station 002619999");
  assert.equal(station("261999901"), "261999901");
});

test("short waves: the frequencies proposed, a test and its answer, and why a ship calls for help", () => {
  const short = (c: Partial<DscCall>): DscCall => ({ ...call("261999901", "002619999", 120, 108, null), hz: 8414.5e3, ...c });
  assert.deepEqual(dscFacts(short({ telecommand: 109, working_hz: [8779e3, 8255.5e3] })), ["→ coast station 002619999", "safety", "8779 kHz / 8255.5 kHz"]);
  assert.equal(dscFacts(short({ telecommand: 118 })).at(-1), "test");
  assert.equal(dscFacts(short({ telecommand: 118, eos: 122 })).at(-1), "answer to a test");
  assert.equal(dscFacts(short({ telecommand: 121 })).at(-1), "asks where it is");
  assert.equal(dscFacts(short({ telecommand: 121, eos: 122, lat: 10.5, lon: 0, utc: "14:05" })).at(-1), "10°30′ N, 0°00′ E at 14:05 UTC");
  assert.deepEqual(dscFacts(short({ format: 112, to: null, category: null, telecommand: 100, nature: 105 })), ["distress alert", "sinking"]);
  assert.deepEqual([short({ format: 112 }), short({ category: 112 }), short({ category: 112, telecommand: 118 }), short({})].map(isDistress), [true, true, false, false]);
  assert.deepEqual([DSC_HZ[0], 8426e3].map(dscBand), ["channel 70 (156.525 MHz)", "8 MHz"]);
});

test("a monitor's calls: one that is tried again is the same, an hour later it is another", () => {
  const at = (at_s: number, c: Partial<DscCall> = {}) => ({ ...call("261999901", "002619999", 120, 108, null, at_s), hz: 8414.5e3, ...c });
  const once = addDsc(undefined, { calls: [at(10)] }, NOW);
  assert.deepEqual(once.map((c) => [c.first, c.last]), [[NOW + 10_000, NOW + 10_000]]);
  assert.deepEqual(addDsc(once, { calls: [at(10)] }, NOW), once);
  const more = addDsc(once, { calls: [at(10), at(100), at(110, { eos: 122 }), at(120, { hz: 8415e3 }), at(3700)] }, NOW);
  assert.deepEqual(more.map((c) => [c.hz, c.eos, c.first - NOW, c.last - NOW]), [
    [8414.5e3, 117, 3700_000, 3700_000],
    [8415e3, 117, 120_000, 120_000],
    [8414.5e3, 122, 110_000, 110_000],
    [8414.5e3, 117, 10_000, 100_000],
  ]);
  const later = addDsc(undefined, { calls: [at(60)] }, NOW);
  assert.deepEqual(joinDsc(once, later), joinDsc(later, once));
  const visit = (...dsc: object[]) => ({ id: NOW, start: NOW, last: NOW, dsc }) as unknown as Visit;
  assert.deepEqual(joinVisits(visit(once[0]), visit(later[0])).dsc!.map((c) => [c.first, c.last]), [[NOW + 10_000, NOW + 60_000]]);
  // a copy of the visits has them, unless they make no sense
  const file = JSON.stringify({ format: "sdretriever-inventory/5", visits: [visit(once[0]), { ...visit({ from: "1", last: NOW }), id: NOW + 1 }] });
  const { rows, unread } = readCopy(file);
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("packet stations by call sign, with whom they sent to and how much", () => {
  const p = (source: string, dest: string, kind: Packet["kind"], at_s: number, via: string[] = []): Packet => ({ at_s, source, dest, via, kind, bytes: 140, text: null, data: null });
  const first = mergePackets(undefined, { packets: [p("DEMSAT", "CQ", "UI", 0.2)], seconds: 1.5 }, NOW - 10_000);
  const next = mergePackets(first, { packets: [p("DEMSAT", "CQ", "UI", 0.2), p("XX9ZZZ-1", "XX9ZZZ-7", "I", 1.0, ["XX9DIG*"])], seconds: 1.5 }, NOW);
  assert.deepEqual(next.stations.map((s) => [s.call, s.frames]), [["XX9ZZZ-1", 1], ["DEMSAT", 2]]);
  assert.deepEqual(packetFacts(next.stations[0]), ["→ XX9ZZZ-7", "via XX9DIG*", "I", "1 frame"]);
  // its last beacon, as text or as the start of its octets, stays until the next one
  const said = mergePackets(next, { packets: [{ ...p("DEMSAT", "CQ", "UI", 0.2), text: "battery 7.9 V" }, p("DEMSAT", "CQ", "S", 0.4)], seconds: 1.5 }, NOW);
  const of = (h: typeof said) => packetFacts(h.stations.find((s) => s.call === "DEMSAT")!).at(-1);
  assert.equal(of(said), "“battery 7.9 V”");
  assert.equal(of(mergePackets(said, { packets: [{ ...p("DEMSAT", "CQ", "UI", 0.2), data: "0b54".repeat(20) }], seconds: 1.5 }, NOW)), `${"0b54".repeat(8)}…`);
});
