// node --experimental-strip-types --test src/cdr.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { cdrElsewhere, cdrFacts, cdrName, cdrNetwork, cdrStations, cdrTitle, mergeCdr, programmeName } from "./cdr.ts";
import type { CdrProgramme, CdrReport } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";

const NOW = 1_796_550_000_000;

const programme = (id: number | null, read = true): CdrProgramme => ({
  id, streams: read ? [{ channels: "stereo", sample_rate_hz: 48_000, language: null }] : [], bit_rate: read ? 31_750 : null, data: false,
});

const report = (more: Partial<CdrReport> = {}): CdrReport => ({
  freq_offset_hz: 200_000, mode: 1, spectrum: 9, hybrid: true, bandwidth_hz: 100_000, span_hz: 396_445, modulation: "QPSK", code_rate: "3/4", bit_rate: 108_000,
  network: { id: 0x123, country: "CHN", name: "Demo network", name_gb: null, frequencies_hz: [98.7e6] },
  neighbours: [], programmes: [programme(1201), programme(1202)], emergency: false, subframes: 8, subframes_total: 8, snr_db: 16, seconds: 1.5, ...more,
});

test("what a weaker capture missed stays from an earlier one of the same network", () => {
  const first = mergeCdr(undefined, report({ neighbours: [{ id: 0x456, frequencies_hz: [101.3e6] }] }), NOW - 60_000);
  const next = mergeCdr(first, report({ programmes: [programme(1201, false), programme(1202, false)] }), NOW);
  assert.deepEqual(next.programmes, [programme(1201), programme(1202)]);
  assert.deepEqual(next.neighbours.map((n) => n.id), [0x456]);
  const bare = mergeCdr(next, report({ network: null, programmes: [] }), NOW);
  assert.equal(cdrName(bare), "Demo network");
  assert.equal(bare.programmes.length, 2);
  // another network takes the place of all of it
  const other = mergeCdr(next, report({ network: { id: 9, country: null, name: "Other", name_gb: null, frequencies_hz: [] }, programmes: [programme(1201, false)] }), NOW);
  assert.deepEqual([cdrName(other), other.neighbours, other.programmes], ["Other", [], [programme(1201, false)]]);
});

test("a name in Chinese characters is read from its bytes, and broken ones are no name", () => {
  const named = (name_gb: number[]) => mergeCdr(undefined, report({ network: { id: 1, country: "CHN", name: null, name_gb, frequencies_hz: [] } }), NOW);
  assert.equal(cdrName(named([0xb9, 0xe3, 0xb2, 0xa5])), "广播");
  assert.equal(cdrNetwork(named([0xb9, 0xe3, 0xb2, 0xa5])), "广播, China");
  assert.equal(cdrName(named([0xff, 0xff, 0x01])), null);
  assert.equal(cdrNetwork(named([0xff])), "ID 1, China");
});

test("a programme in words", () => {
  assert.deepEqual(cdrFacts(programme(1201)), ["stereo", "48 kHz", "31.8 kb/s"]);
  const more: CdrProgramme = { id: null, streams: [{ channels: "5.1", sample_rate_hz: 22_050, language: "zho" }], bit_rate: null, data: true };
  assert.deepEqual(cdrFacts(more), ["5.1", "22.05 kHz", "Chinese", "data"]);
  assert.deepEqual([programmeName(programme(1201)), programmeName(more)], ["ID 1201", "?"]);
  assert.deepEqual(cdrFacts(programme(1, false)), []);
});

test("a station's bands and its FM station are one CDR station", () => {
  const cdr = mergeCdr(undefined, report({ neighbours: [{ id: 0x456, frequencies_hz: [101.3e6, 98.7e6] }] }), NOW);
  const entry = (key: string, cls: string, channelHz: number, heard = true) => ({ key, s: { freq: channelHz }, identity: { class: cls, channelHz, ...(heard && { cdr }) } }) as unknown as Entry;
  const all = [entry("fm", "fm_broadcast", 98.7e6), entry("low", "cdr", 98.7e6), entry("high", "cdr", 98.7e6), entry("alone", "cdr", 90.1e6), entry("other", "fm_broadcast", 103e6, false)];
  assert.deepEqual(cdrStations(all).map((e) => e.key), ["low", "alone"]);
  assert.deepEqual(cdrStations(all.slice(0, 1)).map((e) => e.key), ["fm"]);
  assert.deepEqual(cdrElsewhere(cdr, 98.7e6), [101.3e6]);
  const labelled = (e: Entry) => cdrTitle({ ...e, emitter: { label: "Mine" } } as Entry);
  assert.deepEqual([labelled(all[0]), labelled(all[1])], ["Demo network", "Mine"]);
});
