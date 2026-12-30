// node --experimental-strip-types --test src/sigfox.test.ts
// Sigfox messages (as dsp/src/sigfox.rs hands them over) as device messages.
import assert from "node:assert/strict";
import { test } from "node:test";

// a tiny localStorage, for the "my device" mark; without Vite this is the published build, which shows nothing else
const box = new Map<string, string>();
(globalThis as { localStorage?: Storage }).localStorage = {
  getItem: (k: string) => box.get(k) ?? null,
  setItem: (k: string, v: string) => void box.set(k, v),
  removeItem: (k: string) => void box.delete(k),
} as Storage;

import { classLabel } from "./classes.ts";
import { ismFacts, ismIdentity, ismModel } from "./ism.ts";
import { kindsHeard } from "./kinds.ts";
import { setOwnMeter } from "./meters.ts";
import type { SigfoxMessage } from "./radio/protocol.ts";
import { sigfoxEvents, sigfoxKey, sigfoxSpans } from "./sigfox.ts";

const message = (o: Partial<SigfoxMessage> = {}): SigfoxMessage => ({
  id: 0x00c05e17,
  seq: 412,
  payload: [0x01, 0xd7, 0x2e],
  bit: null,
  wants_reply: false,
  copies: [1, 3],
  baud: 100,
  first_s: 0.5,
  seconds: 1.45,
  freq_hz: 868.178213e6,
  times: [0.5, 4.4],
  snr_db: 17.6,
  ...o,
});

test("a device is told by its number, and its bytes stay hidden until it is the user's own", () => {
  const [ev] = sigfoxEvents({ messages: [message()] }, 12);
  assert.equal(ev.at_s, 12.5);
  assert.equal(ev.freq, 868.1782);
  assert.equal(`${ismModel(ev)} ${ismIdentity(ev)}`, "Sigfox C05E17");
  assert.deepEqual(ismFacts(ev), ["message no. 412", "3 bytes"]);
  setOwnMeter("C05E17", true);
  assert.deepEqual(ismFacts(ev), ["message no. 412", "01 D7 2E"]);
  setOwnMeter("C05E17", false);
});

test("a message of one bit, from a device that waits for an answer", () => {
  const [ev] = sigfoxEvents({ messages: [message({ payload: [], bit: true, wants_reply: true })] });
  assert.deepEqual(ismFacts(ev), ["message no. 412", "a single bit", "waits for a reply"]);
  setOwnMeter("C05E17", true);
  assert.deepEqual(ismFacts(ev), ["message no. 412", "a single bit, 1", "waits for a reply"]);
  setOwnMeter("C05E17", false);
});

test("the transmissions of one message have one key and a span each", () => {
  const [a] = sigfoxEvents({ messages: [message()] });
  const [b] = sigfoxEvents({ messages: [message({ copies: [2], times: [2.4], first_s: 2.4 })] });
  const [c] = sigfoxEvents({ messages: [message({ seq: 413 })] });
  assert.equal(sigfoxKey(a), sigfoxKey(b));
  assert.notEqual(sigfoxKey(a), sigfoxKey(c));
  assert.deepEqual(sigfoxSpans(message()).map(([x, y]) => [x.toFixed(2), y.toFixed(2)]), [["0.40", "2.05"], ["4.30", "5.95"]]);
});

test("the signal's name and its kind", () => {
  const [event] = sigfoxEvents({ messages: [message()] });
  const c = { class: "sigfox", family: "data" as const, confidence: 0.99, evidence: [] };
  const device = { key: "Sigfox|C05E17|", model: "Sigfox", count: 1, first: 1, last: 1, message: event };
  assert.equal(classLabel({ ...c, ism: { devices: [device] } } as Parameters<typeof classLabel>[0]), "Sigfox C05E17");
  assert.equal(classLabel(c), "Sigfox");
  assert.deepEqual(kindsHeard({ type: "ismEvents", events: [event], seconds: 4 }), ["sigfox"]);
});
