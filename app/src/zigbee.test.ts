// node --experimental-strip-types --test src/zigbee.test.ts
// Zigbee and Thread networks (as dsp/src/wpan.rs hands them over) as device messages.
import assert from "node:assert/strict";
import { test } from "node:test";

import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { mergeMessage } from "./lora.ts";
import type { WpanNetwork } from "./radio/protocol.ts";
import { WPAN_HZ, wpanEvents, wpanRange, wpanStretches } from "./zigbee.ts";

const net = (o: Partial<WpanNetwork> = {}): WpanNetwork => ({
  kind: "zigbee",
  pan: 0x1a5e,
  channel: 25,
  ext_pan: null,
  name: null,
  joinable: null,
  nodes: ["0000", "3d51"],
  packets: 9,
  snr_db: 18.4,
  offset_hz: 2.5e6,
  first_s: 0.01,
  last_s: 0.4,
  ...o,
});
const report = (...networks: WpanNetwork[]) => ({ networks, packets: 9, seconds: 0.5 });

test("a network is one entry, with its channel and devices", () => {
  const [ev] = wpanEvents(report(net()), 2472.5e6, 12);
  assert.equal(ev.freq, 2475);
  assert.equal(ev.at_s, 12.4);
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "Zigbee PAN 1A5E");
  assert.deepEqual(ismFacts(ev), ["channel 25", "2 devices"]);
});

test("later stretches add devices, and keep what an earlier beacon said", () => {
  const [first] = wpanEvents(report(net({ kind: "thread", name: "Demo home", joinable: false, nodes: ["5400"] })), 2472.5e6);
  const [later] = wpanEvents(report(net({ kind: null, nodes: ["5400", "5401"] })), 2472.5e6, 30);
  const merged = mergeMessage(first, later);
  assert.equal(`${ismModel(merged)} ${ismIdentity(merged)}`, "Thread Demo home, PAN 1A5E");
  assert.deepEqual(ismFacts(merged), ["channel 25", "2 devices"]);
});

test("a network that lets new devices in says so", () => {
  const [ev] = wpanEvents(report(net({ joinable: true, nodes: [] })), 2472.5e6);
  assert.deepEqual(ismFacts(ev), ["channel 25", "open for new devices"]);
});

test("the monitor's stretches hold every channel between them", () => {
  const all = wpanStretches(WPAN_HZ);
  for (let ch = 11; ch <= 26; ch++) {
    const hz = (2405 + 5 * (ch - 11)) * 1e6;
    assert.ok(wpanRange(hz));
    assert.ok(all.some((c) => Math.abs(c - hz) + 1.5e6 <= 10e6), `channel ${ch}`);
    // a signal's own monitor stays on the stretch that holds it
    const [own, ...rest] = wpanStretches(hz);
    assert.equal(rest.length, 0);
    assert.ok(Math.abs(own - hz) + 1.5e6 <= 10e6, `channel ${ch}`);
  }
});
