// node --experimental-strip-types --test src/drm.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { drmFacts, drmName, drmPlayable, mergeDrm, serviceName, whySilent } from "./drm.ts";
import type { DrmReport, DrmService } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;

const service = (id: number, short_id: number, label: string | null, more: Partial<DrmService> = {}): DrmService => ({
  id, short_id, label, audio: true, language: "en", descriptor: 1, scrambled: false, codec: label ? "HE-AAC v2" : null, stereo: label ? true : null,
  sample_rate: label ? 24_000 : null, ...more,
});

const report = (services: DrmService[], audio = 2): DrmReport => ({
  mode: "B", occupancy: 3, bandwidth_hz: 10_000, reference_offset_hz: 110_000, msc: "64-QAM", sdc: "4-QAM", long_interleaving: true,
  audio_services: audio, data_services: 0, services, fac_ok: 3, fac_total: 3, sdc_ok: 1, sdc_total: 1,
});

test("a label one capture read stays when the next capture's SDC did not carry it", () => {
  const first = mergeDrm(undefined, report([service(0xd00001, 0, "Fictive World"), service(0xd00002, 1, null)]), NOW - 60_000);
  const next = mergeDrm(first, report([service(0xd00001, 0, null), service(0xd00002, 1, "Fictive Music")]), NOW);
  assert.deepEqual(next.services.map((s) => [s.label, s.codec]), [["Fictive World", "HE-AAC v2"], ["Fictive Music", "HE-AAC v2"]]);
  assert.equal(drmName(next), "Fictive World");
});

test("the multiplex keeps as many services as its FAC says, those heard last", () => {
  const first = mergeDrm(undefined, report([service(1, 0, "Old"), service(2, 1, "Kept")]), NOW - 60_000);
  const next = mergeDrm(first, report([service(3, 0, "New"), service(2, 1, null)]), NOW);
  assert.deepEqual(next.services.map((s) => s.label), ["New", "Kept"]);
});

test("a service in words: coding, language, programme type", () => {
  assert.deepEqual(drmFacts(service(1, 0, "Fictive World")), ["HE-AAC v2", "stereo", "English", "news"]);
  // 30 and 31 are indicators, not programme types; a data service has neither coding nor programme type
  assert.deepEqual(drmFacts(service(1, 0, "X", { descriptor: 31, language: null })), ["HE-AAC v2", "stereo"]);
  assert.deepEqual(drmFacts(service(2, 1, null, { audio: false, descriptor: 5, language: null, scrambled: true })), ["data", "scrambled"]);
  assert.equal(serviceName(service(0x4a1b, 0, null)), "ID 004A1B");
});

test("what can be played: sound, not scrambled, in a coding that the browser has", () => {
  const all = [
    service(1, 0, "Data", { audio: false, codec: null }),
    service(2, 1, "Closed", { scrambled: true }),
    service(3, 2, "New", { codec: "xHE-AAC" }),
    service(4, 3, "Old", { codec: "AAC" }),
  ];
  // no browser here, so nothing for xHE-AAC
  assert.deepEqual(drmPlayable(all).map((s) => s.label), ["Old"]);
  assert.deepEqual(all.map(whySilent), [null, "scrambled", "This browser can't play xHE-AAC.", null]);
  (globalThis as { MediaSource?: unknown }).MediaSource = { isTypeSupported: (t: string) => t.includes("mp4a.40.42") };
  try {
    assert.deepEqual(drmPlayable(all).map((s) => s.label), ["New", "Old"]);
  } finally {
    delete (globalThis as { MediaSource?: unknown }).MediaSource;
  }
});
