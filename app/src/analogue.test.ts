import assert from "node:assert/strict";
import { test } from "node:test";

import { dmeName, fmVoiceFacts, mergeFmVoice, pairedMhz, squelchText } from "./analogue.ts";
import type { DmeReport, FmVoiceReport, IridiumReport } from "./radio/protocol.ts";
import { mergeIridium } from "./satellites.ts";

const fm = (over: Partial<FmVoiceReport>): FmVoiceReport => ({ carrier_share: 0.6, deviation_khz: 2.4, speech: false, rhythm: 0.2, ctcss_hz: null, dcs: null, selcall: null, carrier_hz: 1e3, seconds: 1.5, ...over });

test("a channel keeps the tone an earlier capture read, and that speech was heard", () => {
  const a = mergeFmVoice(undefined, fm({ ctcss_hz: 88.5, speech: true }), 1);
  const b = mergeFmVoice(a, fm({}), 2);
  assert.deepEqual([b.ctcss_hz, b.dcs, b.speech, b.at], [88.5, null, true, 2]);
  // a code read later takes the tone's place
  const c = mergeFmVoice(b, fm({ dcs: { code: 23, inverted: true } }), 3);
  assert.deepEqual([c.ctcss_hz, squelchText(c)], [null, "DCS 023 inverted"]);
  assert.equal(squelchText(fm({ ctcss_hz: 67 })), "CTCSS 67.0 Hz");
});

test("a channel keeps the system of a selective call that an earlier capture heard", () => {
  const a = mergeFmVoice(undefined, fm({ selcall: { system: "ZVEI", tone_ms: 70 } }), 1);
  const b = mergeFmVoice(a, fm({ speech: true }), 2);
  assert.deepEqual(fmVoiceFacts(b), ["selective calls (ZVEI)", "speech"]);
});

test("a DME is named by its channel and the frequency it is paired with", () => {
  const d: DmeReport = { pairs: 4000, rate: 2700, spacing_us: 30, mode: "Y", reply: true, channel: 84, paired_hz: 113.75e6, tacan: false, depth15: 0, depth135: 0, seconds: 1.5 };
  assert.deepEqual([dmeName(d), pairedMhz(d)], ["DME 84Y", "113.75"]);
  assert.equal(dmeName({ ...d, tacan: true, mode: "X", channel: 41 }), "TACAN 41X");
});

test("Iridium's satellites add up over captures, each with all its beams", () => {
  const r = (id: number, beams: number[], alt: number | null): IridiumReport => ({ bursts: 9, frames: 4, pages: 2, satellites: [{ id, beams, altitude_km: alt, frames: 4 }], seconds: 1.5 });
  const a = mergeIridium(undefined, r(42, [16], 781), 1);
  const b = mergeIridium(a, r(42, [17, 16], null), 2);
  const c = mergeIridium(b, r(17, [40], 779), 3);
  assert.deepEqual(
    c.satellites.map((s) => [s.id, s.beams, s.altitude_km, s.frames]),
    [
      [17, [40], 779, 4],
      [42, [16, 17], 781, 8],
    ],
  );
});
