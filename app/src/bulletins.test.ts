// node --experimental-strip-types --test src/bulletins.test.ts
// Cell Broadcast pages joined over captures, weather for pilots, and traffic messages in words.
import assert from "node:assert/strict";
import { test } from "node:test";

import { cellMessageKind, cellMessages, keepRds, mergePages, mergeRds, mergeWeather, radioText, stationName, trafficText } from "./bulletins.ts";
import { classLabel } from "./classes.ts";
import type { BroadcastPage, RdsStation } from "./radio/protocol.ts";

const page = (o: Partial<BroadcastPage> = {}): BroadcastPage => ({ id: 50, serial: 16, kind: "info", language: "en", page: 1, of: 1, text: "Hello", ...o });

test("a message's pages come from several captures, and the same page again is one", () => {
  const a = mergePages(undefined, [page({ of: 2, page: 2, text: "world" })], 1);
  assert.deepEqual(cellMessages(a).map((m) => m.text), ["… world"]);
  const b = mergePages(a, [page({ of: 2, text: "Hello" }), page({ of: 2, page: 2, text: "world" })], 2);
  assert.equal(b.length, 2);
  assert.deepEqual(cellMessages(b).map((m) => [m.text, m.at]), [["Hello world", 2]]);
  // a capture without pages takes nothing away
  assert.deepEqual(mergePages(b, undefined, 3), b);
});

test("an alert goes before newer notices", () => {
  const pages = mergePages(mergePages(undefined, [page({ id: 4370, kind: "alert", text: "Storm" })], 1), [page()], 2);
  assert.deepEqual(cellMessages(pages).map((m) => [cellMessageKind(m.kind), m.text]), [["Alert", "Storm"], ["Message to everybody", "Hello"]]);
});

test("an earthquake's first word gives way to its text", () => {
  const quake = page({ id: 0x1100, kind: "alert", language: null, text: "" });
  const first = mergePages(undefined, [quake], 1);
  assert.deepEqual(cellMessages(first).map((m) => m.text), ["Earthquake"]);
  const told = mergePages(first, [quake, page({ id: 0x1100, kind: "alert", of: 2, text: "Strong shaking" }), page({ id: 0x1100, kind: "alert", of: 2, page: 2, text: "in Demo City" })], 2);
  assert.deepEqual(cellMessages(told).map((m) => m.text), ["Strong shaking in Demo City"]);
  assert.deepEqual(mergePages(told, [quake], 3), told);
});

test("a new weather report replaces the older one of its kind and place", () => {
  const a = mergeWeather(undefined, [{ kind: "METAR", place: "KAAA", text: "old" }, { kind: "TAF", place: "KAAA", text: "taf" }], 1);
  const b = mergeWeather(a, [{ kind: "METAR", place: "KAAA", text: "new" }], 2);
  assert.deepEqual(b.map((w) => [w.kind, w.text, w.at]), [["METAR", "new", 2], ["TAF", "taf", 1]]);
  assert.deepEqual(mergeWeather(b, undefined, 3), b);
});

test("traffic is told by kind", () => {
  assert.equal(trafficText([{ kind: "jam", count: 2 }, { kind: "roadworks", count: 1 }, { kind: "new", count: 1 }]), "2 traffic jams, 1 roadworks, 1 other notice");
});

test("a capture too short to hear traffic keeps what an earlier one heard, for the same station only", () => {
  const station = (pi: number, traffic: RdsStation["traffic"], rt: string) => ({ pi, rt, rt_complete: true, tmc: !!traffic?.length, traffic }) as RdsStation;
  const jam = [{ kind: "jam", count: 1 }];
  const kept = mergeRds(station(1, jam, "old"), station(1, [], "new"));
  assert.deepEqual([kept.rt, kept.tmc, kept.traffic], ["new", true, jam]);
  assert.deepEqual(mergeRds(station(2, jam, "old"), station(1, [], "new")).traffic, []);
  assert.deepEqual(mergeRds(station(1, jam, "old"), station(1, [{ kind: "closed", count: 1 }], "new")).traffic, [{ kind: "closed", count: 1 }]);
});

test("a station has no name until all of it came", () => {
  const fm = { class: "fm_broadcast", family: "broadcast", confidence: 0.95, evidence: [] };
  const station = (ps: string, ps_complete: boolean) => ({ pi: 0x1234, ps, ps_complete }) as RdsStation;
  const [part, whole] = [station("RADI  1 ", false), station("RADIO 1 ", true)];
  assert.deepEqual([stationName(part), stationName(whole), stationName(null), stationName(undefined)], ["", "RADIO 1", "", ""]);
  assert.equal(classLabel(fm, part), classLabel(fm));
  assert.equal(classLabel(fm, whole), "RADIO 1 (FM)");
});

test("a reading that starts over keeps the whole name of the same station until it has one again", () => {
  const station = (pi: number, ps: string, ps_complete: boolean) => ({ pi, ps, ps_complete, rt: "" }) as RdsStation;
  const whole = station(1, "RADIO 1 ", true);
  const kept = mergeRds(whole, station(1, "RADI    ", false));
  assert.equal(stationName(kept), "RADIO 1");
  assert.equal(stationName(mergeRds(whole, station(1, "NEWS    ", true))), "NEWS");
  assert.equal(stationName(mergeRds(whole, station(2, "POP     ", false))), "");
  assert.equal(stationName(mergeRds(station(1, "RADI    ", false), station(1, "  O 1 ", false))), "");
  assert.equal(stationName(mergeRds(undefined, whole)), "RADIO 1");
});

test("a station's text is shown once it came whole, and stays until the next one has", () => {
  const station = (rt: string, rt_complete?: boolean, alarm = false) => ({ pi: 1, ps: "", ps_complete: false, rt, rt_complete, alarm }) as RdsStation;
  const [part, whole] = [station("Now:     song", false), station("Now: a song ", true)];
  assert.deepEqual([part, whole, null, undefined, {} as RdsStation].map(radioText), ["", "Now: a song", "", "", ""]);
  // stored before the decoder told: the gaps do
  assert.deepEqual([station("Now: a song"), station("    a song"), station("Now:     song")].map(radioText), ["Now: a song", "", ""]);
  assert.equal(radioText(mergeRds(whole, part)), "Now: a song");
  assert.equal(radioText(mergeRds(whole, station("News", true))), "News");
  assert.equal(radioText(mergeRds(whole, { ...part, pi: 2 })), "");
  // a song's title is no text of a warning
  const warning = station("Stay at home", true, true);
  assert.equal(radioText(mergeRds(whole, station("Stay", false, true))), "");
  assert.equal(radioText(mergeRds(warning, station("Stay", false, true))), "Stay at home");
  assert.equal(radioText(mergeRds(warning, station("Now:", false))), "");
});

test("a programme code that chance bits gave goes, a station that was read stays", () => {
  const station = (ps: string, rt = "") => ({ pi: 0x1234, ps, rt }) as RdsStation;
  const [code, name, text] = [station("        "), station("DEMO    "), station("        ", "a text")];
  assert.equal(keepRds(code, "fm_wide"), undefined);
  assert.equal(keepRds(code, "fm_broadcast"), code);
  assert.equal(keepRds(name, "unknown"), name);
  assert.equal(keepRds(text, "unknown"), text);
  assert.equal(keepRds(undefined, "unknown"), undefined);
});
