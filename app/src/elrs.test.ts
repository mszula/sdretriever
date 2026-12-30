// node --experimental-strip-types --test src/elrs.test.ts
// ExpressLRS links (as dsp/src/elrs.rs hands them over) as device messages.
import assert from "node:assert/strict";
import { test } from "node:test";

import { classLabel } from "./classes.ts";
import { elrsEvents, elrsSpans } from "./elrs.ts";
import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { kindsHeard } from "./kinds.ts";
import { mergeMessage } from "./lora.ts";
import type { ElrsLink } from "./radio/protocol.ts";

const link = (o: Partial<ElrsLink> = {}): ElrsLink => ({
  version: 4,
  packets_per_s: 50,
  bytes: 8,
  telemetry: 16,
  packets: 12,
  channels: [866.425e6, 868e6],
  heard: [[0.5, 866.425e6], [0.52, 868e6]],
  first_s: 0.5,
  packet_s: 0.0186,
  snr_db: 7.4,
  ...o,
});

test("a link goes by its rate, and says how often the aircraft answers", () => {
  const [ev, full, silent] = elrsEvents({ links: [link(), link({ packets_per_s: 100, bytes: 13, telemetry: null, version: 3 }), link({ telemetry: 0 })] }, 8);
  assert.equal(ev.at_s, 8.5);
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "ExpressLRS 50 Hz");
  assert.deepEqual(ismFacts(ev), ["remote control of a drone or a model", "version 4", "telemetry in 1 packet of 16"]);
  assert.equal(ismIdentity(full), "100 Hz Full");
  assert.deepEqual(ismFacts(full), ["remote control of a drone or a model", "version 3"]);
  assert.deepEqual(ismFacts(silent).at(-1), "no telemetry");
});

test("what a link said once stays when it doesn't repeat it", () => {
  const [first] = elrsEvents({ links: [link()] });
  const [later] = elrsEvents({ links: [link({ telemetry: null, packets: 30 })] });
  const merged = mergeMessage(first, later);
  assert.equal(merged.telemetry, 16);
  assert.equal(merged.packets, 30);
  assert.equal(mergeMessage(first, elrsEvents({ links: [link({ telemetry: 0 })] })[0]).telemetry, 0);
});

test("only the packets near a frequency hide something there", () => {
  assert.deepEqual(elrsSpans(link(), 868.3e6, 500e3).map(([a, b]) => [a.toFixed(3), b.toFixed(3)]), [["0.520", "0.539"]]);
});

test("the signal's name and its kind", () => {
  const [event] = elrsEvents({ links: [link()] });
  const c = { class: "elrs", family: "data" as const, confidence: 0.99, evidence: [] };
  const device = { key: "ExpressLRS|50 Hz|", model: "ExpressLRS", count: 1, first: 1, last: 1, message: event };
  assert.equal(classLabel({ ...c, ism: { devices: [device] } } as Parameters<typeof classLabel>[0]), "ExpressLRS 50 Hz");
  assert.equal(classLabel(c), "ExpressLRS");
  assert.deepEqual(kindsHeard({ type: "ismEvents", events: [event], seconds: 4 }), ["elrs"]);
});
