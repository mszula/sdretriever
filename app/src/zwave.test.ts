// node --experimental-strip-types --test src/zwave.test.ts
// Z-Wave networks (as dsp/src/zwave.rs hands them over) as device messages.
import assert from "node:assert/strict";
import { test } from "node:test";

// a tiny localStorage, for the "my network" mark; without Vite this is the published build, which shows nothing else
const box = new Map<string, string>();
(globalThis as { localStorage?: Storage }).localStorage = {
  getItem: (k: string) => box.get(k) ?? null,
  setItem: (k: string, v: string) => void box.set(k, v),
  removeItem: (k: string) => void box.delete(k),
} as Storage;

import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { mergeMessage } from "./lora.ts";
import { setOwnMeter } from "./meters.ts";
import type { ZwaveNetwork } from "./radio/protocol.ts";
import { hoursVisible, saysThings, zwaveEvents } from "./zwave.ts";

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

test("what devices say shows for the user's own network only, the latest of each", () => {
  const says = (value: number) => net({ devices: [{ node: 7, readings: [{ what: "temperature_C", value }, { what: "battery", value: 92 }] }] });
  const [a, b] = [says(21.5), says(22)].flatMap((n) => zwaveEvents({ networks: [n] }));
  const m = mergeMessage(a, b);
  assert.ok(saysThings(m));
  assert.ok(!ismFacts(m).some((f) => f.includes("°C")), ismFacts(m).join(" | "));
  setOwnMeter(String(m.id), true);
  assert.equal(ismFacts(m).at(-1), "device 7: temperature 22.0 °C, battery 92%");
  setOwnMeter(String(m.id), false);
  // a capture that heard only headers keeps what was said before
  const [quiet] = zwaveEvents({ networks: [net()] });
  assert.ok(!saysThings(quiet) && saysThings(mergeMessage(m, quiet)));
});

test("when a home is busy shows for the user's own networks only", () => {
  const [mine, other] = zwaveEvents({ networks: [net(), net({ home: 0xdecafbad })] });
  assert.deepEqual([hoursVisible([mine]), hoursVisible([])], [false, false]);
  setOwnMeter(String(mine.id), true);
  assert.deepEqual([hoursVisible([mine]), hoursVisible([mine, other])], [true, false]);
  setOwnMeter(String(mine.id), false);
});
