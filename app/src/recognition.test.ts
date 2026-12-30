// node --experimental-strip-types --test src/recognition.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { Emitter } from "./inventory.ts";
import type { DetectedSignal, Identified } from "./radio/protocol.ts";
import { foundInWhole, goneAfter, keysOf, lookProgress, needsCapture, nextCaptures, notWorth, ownLine, quick, urges, waitsForMore, wholeOf, type Candidate } from "./recognition.ts";

const V = 1;
const MIN = 60_000;
const signal = (o: Partial<DetectedSignal> = {}): DetectedSignal => ({
  freq: 100e6, freq_lo: 99.9e6, freq_hi: 100.1e6, peak_db: 20, mean_db: 15, activity: 1, kind: "continuous", bursts: 0, sweeps: 40, level_db: -50, clock_spur: false, line: false, ...o,
});
const emitter = (id: Partial<Emitter["identity"]> | null, o: Partial<Emitter> = {}): Emitter =>
  ({ id: 1, freq: 100e6, ...o, ...(id ? { identity: { class: "fm_broadcast", family: "radio", confidence: 0.9, evidence: [], at: 0, v: V, ...id } } : {}) }) as Emitter;
const target = (key: string) => ({ key, freqHz: 100e6, widthHz: 250e3 });
const list = (...entries: [string, Candidate][]) => new Map(entries);

test("HackRF looks around for half a minute and twenty sweeps before a round, a software sweep for one pass", () => {
  assert.equal(lookProgress("hackrf", undefined, 0), 0);
  assert.equal(lookProgress("hackrf", { since: 0, sweeps: 10 }, 60_000), 0.5);
  assert.equal(lookProgress("hackrf", { since: 0, sweeps: 200 }, 15_000), 0.5);
  assert.equal(lookProgress("hackrf", { since: 0, sweeps: 40 }, 30_000), 1);
  assert.equal(lookProgress("rtlsdr", { since: 0, sweeps: 1 }, 0), 1);
});

test("a flash in a single sweep is not worth a capture, a burst that comes back is", () => {
  assert.equal(notWorth(signal({ kind: "bursts", bursts: 1 }), "hackrf"), "brief");
  assert.equal(notWorth(signal({ kind: "bursts", bursts: 2 }), "hackrf"), null);
  assert.equal(notWorth(signal({ peak_db: 8 }), "hackrf"), "weak");
  assert.equal(notWorth(signal({ peak_db: 8 }), "rtlsdr"), null);
});

test("a recognised steady transmitter is left alone, one not looked at is not", () => {
  assert.ok(needsCapture(undefined, 0, V));
  assert.ok(needsCapture(emitter(null), 0, V));
  assert.ok(needsCapture(emitter({ v: V - 1 }), 0, V));
  assert.ok(!needsCapture(emitter({}), 600 * MIN, V));
});

test("what captures could not make out is retried more and more rarely", () => {
  const due = (tries: number) => {
    for (let m = 1; ; m++) if (needsCapture(emitter({ confidence: 0.2 }, { tries }), m * MIN + 1, V)) return m;
  };
  assert.deepEqual([1, 2, 3, 4, 5, 9].map(due), [30, 60, 120, 240, 480, 480]);
});

test("a narrowband cell without a name is asked again, more and more rarely; one that gave it is left alone", () => {
  const cell = (cell_id: number | null) => ({ class: "nbiot", confidence: 0.99, nbiot: { pci: 7, cell_id } }) as Partial<Emitter["identity"]>;
  assert.ok(!needsCapture(emitter(cell(null)), 9 * MIN, V));
  assert.ok(needsCapture(emitter(cell(null)), 11 * MIN, V));
  assert.ok(!needsCapture(emitter(cell(null), { tries: 3 }), 11 * MIN, V));
  assert.ok(!needsCapture(emitter(cell(0x1234567)), 600 * MIN, V));
});

test("a TV multiplex whose programmes came without names is asked again soon, one that named them is left alone", () => {
  const mux = (...names: (string | null)[]) => ({ class: "dtmb", dtmb: { bandwidth_mhz: 8, data: { ts: { services: names.map((name, id) => ({ id, name })) } } } }) as unknown as Partial<Emitter["identity"]>;
  assert.ok(needsCapture(emitter(mux(null, null)), 1.1 * MIN, V));
  assert.ok(!needsCapture(emitter(mux(null, null), { tries: 3 }), 1.1 * MIN, V));
  assert.ok(waitsForMore(emitter(mux(null))));
  for (const known of [mux("Demo 7", null), { class: "dtmb", dtmb: { bandwidth_mhz: 8 } } as unknown as Partial<Emitter["identity"]>]) {
    assert.ok(!needsCapture(emitter(known), 600 * MIN, V));
    assert.ok(!waitsForMore(emitter(known)));
  }
});

test("a line that two captures did not find is the radio's own, until one finds it", () => {
  const after = (line: boolean, ...stands: (number | null)[]) => stands.reduce<number | undefined>((gone, s) => goneAfter({ gone, line }, s, true), undefined);
  assert.ok(!ownLine(undefined));
  assert.ok(!ownLine({ gone: after(true, 0.4) }));
  assert.ok(ownLine({ gone: after(true, 0.4, 1.2) }));
  // a capture that cannot tell says nothing either way, and one that found the line starts over
  assert.ok(ownLine({ gone: after(true, 0.4, null, 1.2) }));
  assert.ok(!ownLine({ gone: after(true, 0.4, 20, 1.2) }));
  assert.equal(after(true, 0.4, 1.2, 20), undefined);
  // what pauses, or is part of something wider, may be missing from a capture for its own reasons
  assert.ok(!ownLine({ gone: after(false, 0.4, 0.4, 0.4) }));
  // something in a target made of several says nothing about each of them; nothing in it says it about all
  assert.equal(goneAfter({ gone: 1, line: true }, 20, false), 1);
  assert.equal(goneAfter({ gone: 1, line: true }, 0.4, false), 2);
});

test("a line one capture did not find gets another soon, and a settled one waits like any unknown", () => {
  const unknown = (gone: number) => emitter({ class: "unknown", confidence: 0.2 }, { gone, tries: gone });
  assert.ok(!needsCapture(unknown(1), 0.9 * MIN, V));
  assert.ok(needsCapture(unknown(1), 1.1 * MIN, V));
  assert.ok(!needsCapture(unknown(2), 59 * MIN, V));
  assert.ok(needsCapture(unknown(2), 61 * MIN, V));
});

test("a cell that has not given its name yet waits longer after each capture without it", () => {
  const lte = (sib1: boolean) => ({ class: "lte", confidence: 0.99, lte: { cells: [{ pci: 1 }], cell: sib1 ? { sib1: {} } : null } }) as unknown as Partial<Emitter["identity"]>;
  assert.ok(waitsForMore(emitter(lte(false))));
  assert.ok(!waitsForMore(emitter(lte(true))));
  assert.ok(needsCapture(emitter(lte(false)), 11 * MIN, V));
  assert.ok(!needsCapture(emitter(lte(false), { tries: 3 }), 11 * MIN, V));
  assert.ok(needsCapture(emitter(lte(false), { tries: 3 }), 41 * MIN, V));
  // a cell read is looked at again for warnings, and more often while it has any
  assert.ok(!needsCapture(emitter(lte(true)), 11 * MIN, V));
  assert.ok(needsCapture(emitter(lte(true)), 16 * MIN, V));
  const warning = (at: number) => ({ class: "lte", confidence: 0.99, lte: { cells: [{ pci: 1 }], cell: { sib1: { warnings_ms: 320 } }, broadcasts: [{ at }] } }) as unknown as Partial<Emitter["identity"]>;
  assert.ok(waitsForMore(emitter(warning(-1))));
  assert.ok(!waitsForMore(emitter(warning(0))));
  assert.ok(needsCapture(emitter(warning(0)), 3 * MIN, V));
  assert.ok(!needsCapture(emitter(warning(-1), { tries: 4 }), 11 * MIN, V));
  const third = (cell_id: number | null) => ({ class: "umts", confidence: 0.99, umts: { cell_id } }) as unknown as Partial<Emitter["identity"]>;
  assert.ok(waitsForMore(emitter(third(null))) && needsCapture(emitter(third(null)), 11 * MIN, V));
  assert.ok(!waitsForMore(emitter(third(5))) && !needsCapture(emitter(third(5)), 11 * MIN, V));
  // OFDM that looks like DAB or DVB-T: a decoder may still name it
  assert.ok(waitsForMore(emitter({ class: "ofdm_dab", confidence: 0.8 })));
  // a confident answer waits for nothing
  assert.ok(!waitsForMore(emitter({})));
});

test("a transmitter on the edge of steady is not captured every time it changes its mind", () => {
  const e = emitter({}, { recheck: true });
  assert.ok(!needsCapture(e, 9 * MIN, V));
  assert.ok(needsCapture(e, 11 * MIN, V));
});

test("only a steady signal high up gets a short capture", () => {
  assert.ok(quick(signal({ freq: 3500e6 })));
  assert.ok(!quick(signal({ freq: 98e6 })), "FM has RDS to wait for");
  assert.ok(!quick(signal({ freq: 3500e6, kind: "bursts" })), "a burst has to come round again");
  assert.ok(!quick(signal({ freq: 1090e6 })), "aircraft transponders");
});

test("only a steady signal nobody has looked at makes a radio stop sweeping at once", () => {
  assert.ok(urges({ s: signal() }));
  assert.ok(!urges({ s: signal({ kind: "bursts", bursts: 3 }) }));
  assert.ok(!urges({ s: signal(), e: emitter({ confidence: 0.2 }) }));
});

test("the capture that gets through most signals for its time goes first, the long one for a lone beacon last", () => {
  const steady = { s: signal() };
  const jobs = [
    { seconds: 20, targets: [target("e9")] },
    { seconds: 1.5, targets: [target("e1")] },
    { seconds: 1.5, targets: [target("e2"), target("e3"), target("e4")] },
  ];
  const left = list(["e1", steady], ["e2", steady], ["e3", steady], ["e4", steady], ["e9", steady]);
  const order: number[] = [];
  while (left.size) {
    const [j] = nextCaptures(jobs, left);
    order.push(jobs.indexOf(j));
    for (const t of j.targets) for (const k of keysOf(t)) left.delete(k);
  }
  assert.deepEqual(order, [2, 1, 0]);
});

test("signals never looked at come before those checked before, whatever their strength", () => {
  const jobs = [
    { seconds: 1.5, targets: [target("e1")] },
    { seconds: 1.5, targets: [target("e2")] },
  ];
  const [j] = nextCaptures(jobs, list(["e1", { s: signal({ peak_db: 40 }), e: emitter({ confidence: 0.2 }) }], ["e2", { s: signal({ peak_db: 11 }) }]));
  assert.equal(j.targets[0].key, "e2");
});

test("a target's other captures come along, and one for nothing on the list is not made", () => {
  const t = target("e1+e2");
  const a = { seconds: 0.25, targets: [t] };
  const b = { seconds: 0.25, targets: [t, target("e3")] };
  const c = { seconds: 0.25, targets: [target("e4")] };
  assert.deepEqual(new Set(nextCaptures([a, b, c], list(["e2", { s: signal() }]))), new Set([a, b]));
  assert.deepEqual(nextCaptures([c], list(["e2", { s: signal() }])), []);
  // a 5G block's captures each look at their own part of it
  const parts = [3.64e9, 3.651e9, 3.662e9].map((freqHz) => ({ seconds: 0.08, targets: [{ ...target("e5"), freqHz }] }));
  assert.deepEqual(new Set(nextCaptures([c, ...parts], list(["e5", { s: signal() }]))), new Set(parts));
});

test("a look at all of a recording speaks for what a decoder placed, or for what is alone there", () => {
  const whole = wholeOf(226e6, 228e6);
  assert.deepEqual([whole.freq, whole.freq_lo, whole.freq_hi], [227e6, 226.25e6, 227.75e6]);
  const says = (o: object, family = "broadcast") => ({ classification: { class: "x", family, confidence: 0.9, evidence: [{ key: "snr_db", value: 12 }] }, lte: [], freq_hz: null, channel_hz: null, ...o }) as unknown as Identified;
  const dab = foundInWhole(says({ freq_hz: 227.361e6, channel_hz: 227.36e6 }), whole, false)!;
  assert.deepEqual([dab.freq, dab.freq_hi - dab.freq_lo, dab.peak_db], [227.36e6, 1.5e6, 12]);
  // of an LTE carrier, its own width
  const lte = foundInWhole(says({ channel_hz: 803.5e6, lte: [{ freq_hz: 795.5e6, occupied_hz: 9e6 }, { freq_hz: 803.5e6, occupied_hz: 4.5e6 }] }), wholeOf(791e6, 811e6), false)!;
  assert.deepEqual([lte.freq_lo, lte.freq_hi], [801.25e6, 805.75e6]);
  // features alone: of the only thing there, not of several together
  assert.equal(foundInWhole(says({}), whole, false), null);
  assert.equal(foundInWhole(says({}), whole, true)?.freq, 227e6);
  assert.equal(foundInWhole(says({ channel_hz: 227.36e6 }, "unknown"), whole, true), null);
});
