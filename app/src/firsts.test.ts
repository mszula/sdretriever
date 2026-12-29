import assert from "node:assert/strict";
import { test } from "node:test";

import { fileOf, kindsHeard, kindsIn, lasts, Tail } from "./firsts.ts";
import { PULSES } from "./pulses.ts";
import type { Classification, FromRadio, Identified } from "./radio/protocol.ts";

type Read = Parameters<typeof kindsIn>[0][number];
const read = (cls: string, family: string, confidence: number, models: string[] = []): Read => ({
  classification: { class: cls, family, confidence, evidence: [] } as Classification,
  ism: models.map((model) => ({ model })) as Identified["ism"],
});

test("a kind of signal is what a decoder stood behind, and no voice", () => {
  assert.deepEqual(kindsIn([read("lte", "cellular", 1), read("lte", "cellular", 0.98), read("dvbt2", "tv", 0.9)]), ["lte"]);
  assert.deepEqual(kindsIn([read("fm_voice", "voice", 0.97)]), []);
  // devices go by their model; one that no decoder knows has none
  assert.deepEqual(kindsIn([read("ism_device", "data", 1, ["Made-Up-TH1", PULSES, "Made-Up-TH1"])]), ["Made-Up-TH1"]);
  assert.deepEqual(kindsIn([]), []);
});

test("a monitor has read something once its report holds a whole one", () => {
  const navtex = (whole: boolean) => ({ type: "navtex", freqHz: 518e3, seconds: 9, summary: { on_air: [], messages: [{ whole }] } }) as unknown as FromRadio;
  assert.deepEqual(kindsHeard(navtex(false)), []);
  assert.deepEqual(kindsHeard(navtex(true)), ["navtex"]);
  const hams = { type: "hams", freqHz: 14.1e6, seconds: 9, summary: { read: 3, stations: [{ mode: "ft8" }, { mode: "wspr" }, { mode: "ft8" }] } } as unknown as FromRadio;
  assert.deepEqual(kindsHeard(hams), ["ft8", "wspr"]);
  assert.deepEqual(kindsHeard({ type: "stopped" }), []);
  // two minutes of WSPR have to fit
  assert.ok(lasts("hams") > 120 && lasts("ais") < 10);
});

test("the tail holds the end of a stream", () => {
  const t = new Tail(10);
  const bytes = () => t.all().flatMap((p) => [...p]);
  t.push(Uint8Array.of(1, 2, 3));
  assert.deepEqual(bytes(), [1, 2, 3]);
  const shared = new Uint8Array(4);
  for (let k = 0; k < 9; k++) t.push(shared.fill(k)); // the stream reuses its buffer
  assert.ok(bytes().length >= 10 && bytes().length < 14);
  assert.deepEqual(bytes().slice(-10), [6, 6, 7, 7, 7, 7, 8, 8, 8, 8]);
});

test("the name says the frequency and the rate to dsp/examples/recordings.rs", () => {
  assert.equal(fileOf("LaCrosse TX/141", { centerHz: 433.62e6, fs: 2_400_000 }), "433620kHz_2400000sps_LaCrosse-TX-141.cs8");
});
