// node --experimental-strip-types --test src/zwave.test.ts
// Z-Wave networks (as dsp/src/zwave.rs hands them over) as device messages.
import assert from "node:assert/strict";
import { test } from "node:test";

import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { mergeMessage } from "./lora.ts";
import type { ZwaveNetwork } from "./radio/protocol.ts";
import { zwaveEvents } from "./zwave.ts";

const net = (o: Partial<ZwaveNetwork> = {}): ZwaveNetwork => ({
  home: 0x0badc0de,
  freq_hz: 868.4213e6,
  rates_kbps: [40],
  nodes: [1, 7],
  frames: 2,
  first_s: 0.5,
  last_s: 1.2,
  snr_db: 21.6,
  ...o,
});

test("a network is one entry with its home ID, devices and rate", () => {
  const [ev] = zwaveEvents({ networks: [net()] }, 12);
  assert.equal(ev.at_s, 12.5);
  assert.equal(ev.freq, 868.421);
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "Z-Wave 0BADC0DE");
  assert.deepEqual(ismFacts(ev), ["2 devices", "controller heard", "40 kbit/s"]);
});

test("later frames add devices and rates in their order, on the same entry", () => {
  const [a] = zwaveEvents({ networks: [net({ nodes: [12, 100] })] });
  const [b] = zwaveEvents({ networks: [net({ nodes: [7], rates_kbps: [9.6, 100] })] }, 30);
  assert.equal(a.id, b.id);
  const m = mergeMessage(a, b);
  assert.equal(m.nodes, "7 12 100");
  assert.deepEqual(ismFacts(m), ["3 devices", "9.6, 40, 100 kbit/s"]);
});

test("two networks stay apart", () => {
  const [a, b] = zwaveEvents({ networks: [net(), net({ home: 0xdecafbad })] });
  assert.notEqual(a.id, b.id);
});
