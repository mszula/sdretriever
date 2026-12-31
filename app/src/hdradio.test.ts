// node --experimental-strip-types --test src/hdradio.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { hdHz, hdPlayable, hdPrograms, hdStations, mergeHd } from "./hdradio.ts";
import type { HdProgram, HdStation } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";

const NOW = 1_796_550_000_000;

const program = (number: number, title: string | null = null, artist: string | null = null, kind: number | null = 5): HdProgram => ({ number, kind, title, artist, album: null, sound: null });

const station = (more: Partial<HdStation> = {}): HdStation => ({
  mode: 1, name: "DEMO-FM", slogan: "Made up", message: null, alert: null, programs: [program(1, "Sideband Blues", "The Subcarriers"), program(2)],
  blocks: 20, mer_db: 12, freq_offset_hz: 40, ...more,
});

test("what a short capture missed stays, and a new song takes the place of the old one", () => {
  const first = mergeHd(undefined, station({ alert: "Test" }), NOW - 60_000);
  const brief = mergeHd(first, station({ slogan: null, programs: [program(2, null, null, null)] }), NOW);
  assert.equal(brief.slogan, "Made up");
  assert.deepEqual(brief.programs, first.programs);
  // the alert is over
  assert.equal(brief.alert, null);
  const next = mergeHd(brief, station({ programs: [program(1, "Cyclic Prefix"), program(3)] }), NOW);
  assert.deepEqual(next.programs.map((p) => [p.number, p.title, p.artist]), [[1, "Cyclic Prefix", null], [2, null, null], [3, null, null]]);
});

test("another station on the frequency takes the place of all of it", () => {
  const first = mergeHd(undefined, station(), NOW - 60_000);
  const other = mergeHd(first, station({ name: "WAVE", slogan: null, programs: [program(1)] }), NOW);
  assert.deepEqual([other.name, other.slogan, other.programs], ["WAVE", null, [program(1)]]);
  // one whose name was not read yet may be the same
  assert.equal(mergeHd(first, station({ name: null }), NOW).name, "DEMO-FM");
});

test("the programmes in a line", () => {
  assert.equal(hdPrograms(mergeHd(undefined, station(), NOW)), "HD1 The Subcarriers – Sideband Blues, HD2 rock");
  assert.equal(hdPrograms(mergeHd(undefined, station({ programs: [program(1, null, null, 0), program(2, null, null, 77)] }), NOW)), "HD1, HD2");
});

test("the programmes that can be played", () => {
  const numbers = (h: Parameters<typeof hdPlayable>[0]) => hdPlayable(h).map((p) => p.number);
  const known = station({ programs: [{ ...program(1), sound: true }, { ...program(2), sound: true }, { ...program(3), sound: false }] });
  // a capture is too short to tell, and one that is doesn't forget
  const heard = mergeHd(mergeHd(undefined, known, NOW), station({ programs: [program(1), program(2), program(3), program(4)] }), NOW);
  assert.deepEqual(numbers(heard), [1, 2, 4]);
  // from before the sound could be played
  assert.deepEqual(numbers({ mode: 1, programs: [{ number: 1, kind: null, title: null, artist: null, album: null }] }), [1]);
  // the all-digital modes have their programmes elsewhere
  assert.deepEqual(numbers({ ...heard, mode: 6 }), []);
});

test("a programme plays on its station's FM signal, in the middle of the channel", () => {
  assert.equal(hdHz({ s: { freq: 98.54e6 }, identity: { channelHz: 98.7e6 } } as unknown as Entry), 98.7e6);
});

test("a station's sidebands and its FM signal are one station", () => {
  const hd = mergeHd(undefined, station(), NOW);
  const entry = (key: string, cls: string, channelHz: number, heard = true) => ({ key, s: { freq: channelHz }, identity: { class: cls, channelHz, ...(heard && { hd }) } }) as unknown as Entry;
  const all = [entry("low", "hd_radio", 98.7e6), entry("fm", "fm_broadcast", 98.7e6), entry("high", "hd_radio", 98.7e6), entry("alone", "hd_radio", 90.1e6), entry("other", "fm_broadcast", 103e6, false)];
  assert.deepEqual(hdStations(all).map((e) => e.key), ["fm", "alone"]);
});
