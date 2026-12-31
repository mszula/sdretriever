// node --experimental-strip-types --test src/voice.test.ts
// Digital voice (as dsp/src/dmr.rs and voice.rs hand it over) in words, and radiosondes' names. Call signs and
// numbers are made up.
import assert from "node:assert/strict";
import { test } from "node:test";

import type { DmrCall, DmrSummary, VoiceCall, VoiceReport } from "./radio/protocol.ts";
import { balloonRange, sondeName, titleOf } from "./sonde.ts";
import { callLines, digitalVoiceRange, dmrCallText, dmrLast, dmrPart, heardText, modesHeard, voiceCallText } from "./voice.ts";

const call = (o: Partial<VoiceCall> = {}): VoiceCall => ({
  mode: "D-STAR",
  from: "N0CALL",
  to: "CQCQCQ",
  via: [],
  group: null,
  encrypted: null,
  emergency: false,
  first_s: 2,
  last_s: 7,
  ended: true,
  ...o,
});
const dmr: DmrCall = { slot: 1, group: true, target: 100, source: 1234567, emergency: false, privacy: true, fid: 0, cc: 1, first_s: 1, last_s: 4, ended: true };

test("a call says who talks to whom, in each mode's terms", () => {
  assert.equal(voiceCallText(call({ via: ["N0RPT B", "N0RPT G"] })), "everyone ← N0CALL, via N0RPT B, N0RPT G");
  assert.equal(voiceCallText(call({ mode: "YSF", to: "ALL" })), "everyone ← N0CALL");
  assert.equal(voiceCallText(call({ mode: "P25", from: "4711", to: "815", group: true, encrypted: true })), "group 815 ← radio 4711, encrypted");
  assert.equal(voiceCallText(call({ mode: "P25", from: "4711", to: "4712", group: false, emergency: true })), "to radio 4712 ← radio 4711, EMERGENCY");
  assert.equal(voiceCallText(call({ mode: "NXDN", from: "1201", to: "77", group: true })), "group 77 ← radio 1201");
  assert.equal(voiceCallText(call({ mode: "M17", to: "ALL" })), "everyone ← N0CALL");
  assert.equal(dmrCallText(dmr), "group 100 ← radio 1234567, slot 1, encrypted");
});

test("a call that names only one side, or nobody", () => {
  assert.equal(voiceCallText(call({ to: null })), "N0CALL");
  assert.equal(voiceCallText(call({ mode: "P25", from: null, to: "815", group: true })), "group 815");
  assert.equal(voiceCallText(call({ from: null, to: null })), "a call, nobody named yet");
});

test("saved calls and this session's of both decoders make one list in time order", () => {
  const { first_s: _a, last_s: _b, ...saved } = call();
  const live = {
    startedAt: 100_000,
    summary: { bursts: 9, voice: 4, data: 0, idle: 0, sources: ["bs"], colour_codes: [1], calls: [dmr], csbk: [], seconds: 9 },
    voice: { frames: 3, modes: ["D-STAR"], nacs: [], rans: [], colours: [], calls: [call()], seconds: 9 },
  };
  const lines = callLines(null, { modes: ["D-STAR"], nacs: [], calls: [{ ...saved, first: 5_000, last: 6_000 }], at: 6_000 }, live);
  assert.deepEqual(lines.map((l) => [l.mode, l.first]), [["D-STAR", 5_000], ["DMR", 101_000], ["D-STAR", 102_000]]);
});

test("what was heard names the mode", () => {
  assert.equal(heardText(null, null, 5), null);
  assert.equal(heardText(null, { frames: 1, modes: ["P25"], nacs: [0x293], rans: [], colours: [], calls: [], seconds: 5 }, 5.2), "1 P25 frame in 5 s. Scan paused.");
});

test("DMR's sync by chance in another mode does not name the channel", () => {
  const chance: DmrSummary = { bursts: 1, voice: 0, data: 1, idle: 0, sources: ["bs"], colour_codes: [], calls: [], csbk: [], seconds: 30 };
  const m17: VoiceReport = { frames: 700, modes: ["M17"], nacs: [], rans: [], colours: [], calls: [], seconds: 30 };
  const silent: VoiceReport = { ...m17, frames: 0, modes: [] };
  assert.equal(dmrPart(chance, m17), null);
  assert.equal(heardText(dmrPart(chance, m17), m17, 30), "700 M17 frames in 30 s. Scan paused.");
  // with nothing else on the channel, or with what only DMR has, it is DMR
  assert.equal(dmrPart(chance, silent), chance);
  assert.ok(dmrPart({ ...chance, colour_codes: [1] }, m17));
  assert.ok(dmrPart({ ...chance, calls: [dmr] }, m17));
});

test("a dPMR talkgroup has asterisks for the digits that may be any", () => {
  const c: VoiceCall = { mode: "dPMR", from: "1230021", to: "12300**", via: [], group: true, encrypted: null, emergency: false, first_s: 0, last_s: 1, ended: true };
  assert.equal(voiceCallText(c), "group 12300** ← radio 1230021");
});

test("digital voice is looked for on narrow-band radio only", () => {
  for (const hz of [145.6e6, 162e6, 438.55e6, 460e6, 851e6, 1297e6]) assert.ok(digitalVoiceRange(hz), String(hz));
  for (const hz of [100e6, 127e6, 600e6, 1090e6, 2.44e9]) assert.ok(!digitalVoiceRange(hz), String(hz));
});

test("a sonde is called by its model, else its make; the ones saved before had no make", () => {
  assert.equal(sondeName({ kind: "DFM", model: "DFM-17", serial: "12345678" }), "DFM-17 12345678");
  assert.equal(sondeName({ kind: "M20", model: null, serial: "012-2-34567" }), "M20 012-2-34567");
  assert.equal(sondeName({ serial: "S1234567" }), "RS41 S1234567");
  assert.equal(titleOf(sondeName({ serial: "S1234567" })), "Radiosonde RS41 S1234567");
});

test("a radio amateurs' balloon is no radiosonde", () => {
  assert.equal(titleOf(sondeName({ kind: "Horus", model: null, serial: "4242" })), "Balloon Horus 4242");
  assert.ok(balloonRange(434.2e6) && balloonRange(144.3e6) && !balloonRange(403e6) && !balloonRange(446e6 + 5e6));
});

test("a channel is named by the mode heard there last", () => {
  const dmr = { at: 1000 };
  const nxdn = { at: 2000, modes: ["NXDN"] };
  assert.ok(!dmrLast(dmr, nxdn));
  assert.deepEqual(modesHeard(dmr, nxdn), ["NXDN", "DMR"]);
  assert.ok(dmrLast({ at: 3000 }, nxdn));
  assert.deepEqual(modesHeard({ at: 3000 }, nxdn), ["DMR", "NXDN"]);
  assert.ok(dmrLast(dmr, undefined));
  assert.ok(!dmrLast(undefined, nxdn));
  assert.deepEqual(modesHeard(undefined, nxdn), ["NXDN"]);
});

test("an amateur's text and place go with the call", () => {
  assert.equal(voiceCallText(call({ text: "CQ CQ", lat: 52.23, lon: 21.01 })), "everyone ← N0CALL, “CQ CQ”, at 52.2300, 21.0100");
});
