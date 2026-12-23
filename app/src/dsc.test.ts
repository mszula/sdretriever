// node --experimental-strip-types --test src/dsc.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { dscFacts, mergeDsc, station } from "./dsc.ts";
import { mergePackets, packetFacts } from "./packet.ts";
import type { DscCall, Packet } from "./radio/protocol.ts";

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
