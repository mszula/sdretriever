// node --experimental-strip-types --test src/btc.test.ts
// Bluetooth Classic connections (as dsp/src/btc.rs hands them over) as device messages.
import assert from "node:assert/strict";
import { test } from "node:test";

import { btcEvents } from "./btc.ts";
import { cardAndBeside, heardDevices, ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { mergeMessage } from "./lora.ts";
import type { BtcPiconet, BtcReport } from "./radio/protocol.ts";

const link = (o: Partial<BtcPiconet> = {}): BtcPiconet => ({ lap: 0x0badc0, uap: null, packets: 12, channels: [3, 41], kind: null, first_s: 0.05, last_s: 0.4, snr_db: 21.4, ...o });
const report = (...piconets: BtcPiconet[]): BtcReport => ({ piconets, packets: 12, inquiry: false, channels_heard: 20, seconds: 0.5 });

test("a connection is one entry with a part of its address and the channels it was heard on", () => {
  const [ev] = btcEvents(report(link()), 30);
  assert.equal(ev.at_s, 30.05);
  assert.equal(ev.freq, 2405);
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "Bluetooth Classic …0B:AD:C0");
  assert.deepEqual(ismFacts(ev), ["heard on 2 channels"]);
});

test("later stretches add channels, the next byte of the address and what it is used for", () => {
  const [a] = btcEvents(report(link({ kind: "stream" })));
  const [b] = btcEvents(report(link({ uap: 0x5a, channels: [41, 60], kind: "idle" })), 2);
  assert.equal(a.id, b.id);
  const m = mergeMessage(a, b);
  assert.equal(ismIdentity(m), "…5A:0B:AD:C0");
  assert.deepEqual(ismFacts(m), ["long packets, like music or a file", "heard on 3 channels"]);
  // a stretch that didn't learn the byte doesn't take it away
  assert.equal(ismIdentity(mergeMessage(m, a)), "…5A:0B:AD:C0");
});

test("on another signal's channel a connection goes beside its card", () => {
  const events = [...btcEvents(report(link())), { model: "IEEE 802.15.4", id: "1A5E", channel: 15 }];
  assert.deepEqual(cardAndBeside(events, "wifi"), { card: null, beside: events });
  assert.deepEqual(cardAndBeside(events, "btc"), { card: [events[0]], beside: [events[1]] });
  assert.deepEqual(cardAndBeside(events, "wpan"), { card: [events[1]], beside: [events[0]] });
  // a sensor's message is always the signal's own
  const sensor = [{ model: "Acurite-Tower", id: 7 }];
  assert.deepEqual(cardAndBeside(sensor, "ism_device"), { card: sensor, beside: [] });
  assert.deepEqual(cardAndBeside(null, "fm_broadcast"), { card: null, beside: [] });
});

test("a device heard twice is listed once, with what both messages said", () => {
  const [a] = btcEvents(report(link({ uap: 0x5a })));
  const [b] = btcEvents(report(link({ channels: [77] })));
  const d = (message: typeof a, last: number) => ({ key: "k", model: a.model, count: 1, first: 0, last, message });
  const [got, ...more] = heardDevices([], [d(b, 20), d(a, 10)]);
  assert.equal(more.length, 0);
  assert.equal(got.d.last, 20);
  assert.equal(ismIdentity(got.d.message), "…5A:0B:AD:C0");
  assert.deepEqual(ismFacts(got.d.message), ["heard on 3 channels"]);
});
