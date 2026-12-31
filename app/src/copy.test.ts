// node --experimental-strip-types --test src/copy.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { joined, joinEmitters, joinVisits, NotACopy, pairs, readCopy, type Rows } from "./copy.ts";
import type { AisSaved } from "./ais.ts";
import type { Emitter, Identity } from "./inventory.ts";
import type { Visit } from "./visits.ts";

const T = Date.UTC(2026, 11, 1, 12);
const MIN = 60_000;
const V = 7;

const emitter = (freq: number, more: Partial<Emitter> = {}): Emitter => ({
  id: 1,
  visit: T,
  freq,
  freqLo: freq - 50e3,
  freqHi: freq + 50e3,
  band: "FM radio",
  category: "broadcast",
  kind: "continuous",
  clockSpur: false,
  peakDb: 20,
  firstSeen: T,
  lastSeen: T + MIN,
  seen: 5,
  radios: ["hackrf"],
  places: [],
  ...more,
});
const identity = (cls: string, at: number, more: Partial<Identity> = {}): Identity => ({ class: cls, family: "broadcast", confidence: 0.9, evidence: [], at, v: V, ...more });
const file = (rows: Partial<Record<keyof Rows, unknown[]>>, format = "sdretriever-inventory/5") => JSON.stringify({ format, visits: [{ id: T, start: T, last: T + MIN }], ...rows });

test("a file that is no copy says so, and so does one from a newer version", () => {
  for (const bad of ["", "not json", "[]", "null", "{}", '{"format":5}', '{"format":"other-inventory/5"}', '{"format":"sdretriever-inventory/0"}']) assert.throws(() => readCopy(bad), NotACopy, bad);
  assert.throws(() => readCopy(file({}, "sdretriever-inventory/6")), /newer version/);
});

test("a copy is read as it was written", () => {
  const rows = {
    visits: [{ id: T, start: T, last: T + MIN, name: "Home" }],
    emitters: [emitter(98.3e6, { label: "Mine", identity: identity("fm_broadcast", T) })],
    sessions: [{ id: 1, start: T, radios: ["hackrf"] }],
    events: [{ id: 1, visit: T, at: T, kind: "new", emitterId: 1, freq: 98.3e6 }],
    aprs: [{ visit: T, call: "N0CALL", first: T, last: T }],
    devices: [{ visit: T, key: "a|1|", model: "a", count: 2, first: T, last: T, freqHz: 433.92e6, message: { model: "a" } }],
    pictures: [
      { visit: T, kind: "fax", hz: 7880e3, at: T, last: T + MIN, width: 1810, height: 900, whole: true, image: "data:image/webp;base64,UklGRg==" },
      { visit: T, kind: "lrpt", from: "Meteor-M N2-4", hz: 137.9e6, at: T, last: T + MIN, width: 392, height: 162, whole: true, image: "data:image/jpeg;base64,AAAA" },
      { visit: T, kind: "geosat", from: "GOES-19", product: { kind: "picture", code: "CMIP", satellite: "GOES-19", region: "disk", sector: null, channel: 13, um: 10.3 }, taken: T, hz: 1694.1e6, at: T, last: T + MIN, width: 1808, height: 1808, whole: true, image: "data:image/webp;base64,UklGRg==" },
    ],
  };
  assert.deepEqual(readCopy(file(rows)), { rows, unread: 0 });
});

test("rows that would break the app are left out and counted, and the rest is read", () => {
  const good = emitter(98.3e6);
  const { rows, unread } = readCopy(
    file({
      emitters: [good, null, { ...good, freq: "98.3" }, { ...good, radios: undefined }, { ...good, label: {} }, { ...good, lastSeen: 1e300 }, { ...good, identity: { class: "fm_broadcast" } }, { ...good, visit: 5 }, { ...good, id: undefined }],
      events: [{ at: 1e300, kind: "new" }],
      devices: [{ visit: T, key: "a", model: "a", count: 1, first: T, last: T, freqHz: 433.92e6 }],
      pictures: [{ visit: T, kind: "fax", hz: 7880e3, at: T, last: T, width: 1810, height: 900, whole: true, image: "https://example.com/seen.png" }],
    }),
  );
  assert.deepEqual(rows.emitters, [good]);
  assert.deepEqual([rows.events, rows.devices, rows.pictures, unread], [[], [], [], 11]);
});

test("a picture that is no picture of the app's is left out", () => {
  const lrpt = (image: string) => ({ image, width: 1, height: 1, lines: 1, drawn: [], spacecraft: null, frames: 1, startedAt: T, at: T });
  const read = (image: string) => readCopy(file({ emitters: [emitter(137.1e6, { identity: identity("meteor_lrpt", T, { lrpt: lrpt(image) }) })] })).rows.emitters[0].identity;
  assert.equal(read("data:image/jpeg;base64,AAAA")?.lrpt?.image, "data:image/jpeg;base64,AAAA");
  assert.equal(read("https://example.com/seen.jpg")?.lrpt, undefined);
  assert.equal(read("javascript:alert(1)")?.class, "meteor_lrpt");
});

test("what was saved before there were visits makes one, also under the app's old name", () => {
  const { visit: _, ...old } = emitter(98.3e6, { firstSeen: T - MIN, lastSeen: T });
  const { rows } = readCopy(JSON.stringify({ format: "eter-inventory/2", emitters: [old, { ...old, lastSeen: T + MIN }], sessions: [], events: [{ at: T, kind: "new" }] }));
  assert.deepEqual(rows.visits, [{ id: T - MIN, start: T - MIN, last: T + MIN }]);
  assert.deepEqual([...rows.emitters, ...rows.events].map((r) => r.visit), [T - MIN, T - MIN, T - MIN]);
});

test("a signal in the copy is found here by when it was first heard, then by its frequency", () => {
  // two neighbours of one sweep, one found later on, and one that only the copy has; ids say nothing
  const here = [emitter(98.3e6, { id: 11 }), emitter(98.36e6, { id: 12 }), emitter(433.92e6, { id: 13, firstSeen: T + 5 * MIN })];
  const copy = [emitter(98.35e6, { id: 13 }), emitter(98.31e6, { id: 11 }), emitter(433.93e6, { id: 12, firstSeen: T + 9 * MIN }), emitter(868.3e6, { id: 14 })];
  const p = pairs(here, copy);
  assert.deepEqual(copy.map((c) => p.get(c)?.id), [12, 11, 13, undefined]);
});

test("one here is not taken for two of the copy's", () => {
  const here = [emitter(98.3e6)];
  const copy = [emitter(98.31e6, { firstSeen: T + MIN }), emitter(98.32e6, { firstSeen: T + 2 * MIN })];
  assert.equal(pairs(here, copy).size, 1);
});

test("the state heard later stays, with what only the other knows", () => {
  const place = (time: number) => ({ lat: 1, lon: 2, accuracy: 10, time, peakDb: 10 });
  const here = emitter(98.3e6, { id: 3, label: "Mine", peakDb: 30, places: [place(T), place(T + 1)], identity: identity("fm_broadcast", T) });
  const newer = emitter(98.31e6, { id: 9, note: "Loud", firstSeen: T - MIN, lastSeen: T + 5 * MIN, seen: 9, radios: ["rtlsdr"], places: [place(T + 1), place(T + 2)], identity: identity("ofdm_dab", T + MIN) });
  const j = joinEmitters(here, newer, V);
  assert.deepEqual([j.id, j.freq, j.label, j.note, j.peakDb, j.firstSeen, j.lastSeen, j.seen], [3, 98.31e6, "Mine", "Loud", 30, T - MIN, T + 5 * MIN, 9]);
  assert.deepEqual(j.radios, ["hackrf", "rtlsdr"]);
  assert.deepEqual(j.places.map((p) => p.time), [T, T + 1, T + 2]);
  assert.equal(j.identity?.class, "ofdm_dab");
  // the other way round: an older copy changes nothing but what was missing
  const back = joinEmitters({ ...newer, label: "Named here" }, here, V);
  assert.deepEqual([back.id, back.freq, back.label, back.note, back.identity?.class], [9, 98.31e6, "Named here", "Loud", "ofdm_dab"]);
});

test("an identity keeps what decoders read before it", () => {
  const dmr = { sources: ["BS"], colour_codes: [1], bursts: 4, calls: [], at: T };
  const here = emitter(440e6, { identity: identity("dmr", T, { dmr }) });
  const j = joinEmitters(here, emitter(440e6, { lastSeen: T + 5 * MIN, identity: identity("nfm", T + MIN) }), V);
  assert.deepEqual([j.identity?.class, j.identity?.dmr], ["nfm", dmr]);
});

test("a copy read again changes nothing", () => {
  const e = emitter(98.3e6, { label: "Mine", places: [{ lat: 1, lon: 2, accuracy: 10, time: T, peakDb: 10 }], identity: identity("fm_broadcast", T) });
  const again = JSON.parse(JSON.stringify(e)) as Emitter;
  assert.equal(pairs([e], [again]).get(again), e);
  assert.deepEqual(JSON.parse(JSON.stringify(joinEmitters(e, again, V))), again);
});

test("a visit gone on with in two browsers has the ships and aircraft of both", () => {
  const ship = (mmsi: number, last: number, name: string | null = null) => ({ mmsi, last, first: T, name, messages: 1, trail: [] }) as unknown as AisSaved;
  const plane = (reg: string, last: number) => ({ reg, flight: null, messages: 1, first: T, last });
  const here = { id: T, start: T, last: T + 2 * MIN, name: "Harbour", opened: T, ais: { messages: 9, ships: [ship(1, T + 2 * MIN, "ONE"), ship(2, T)] }, acars: { count: 1, aircraft: [plane("N-1", T)], messages: [] } };
  const copy = { id: T, start: T, last: T + 5 * MIN, opened: T + MIN, ais: { messages: 4, ships: [ship(1, T), ship(3, T + 5 * MIN)] }, acars: { count: 2, aircraft: [plane("N-2", T + MIN)], messages: [] } };
  const v = joinVisits(here, copy);
  assert.deepEqual([v.name, v.last, v.opened, v.ais?.messages, v.acars?.count], ["Harbour", T + 5 * MIN, T, 9, 2]);
  assert.deepEqual(v.ais?.ships.map((s) => [s.mmsi, s.name]), [[3, null], [1, "ONE"], [2, null]]);
  assert.deepEqual(v.acars?.aircraft.map((a) => a.reg), ["N-2", "N-1"]);
});

test("a programme guide in both, the later word on a time holds", () => {
  const show = (at: number, title: string) => ({ at, for_s: 1800, title });
  const visit = (now: number, events: object[]) => ({ id: T, start: T, last: T, guide: { now, channels: [{ network: 1, ts: 2, service: 3, events }] } }) as unknown as Visit;
  const here = visit(T, [show(T, "News"), show(T + 30 * MIN, "Weather")]);
  const copy = visit(T + 5 * MIN, [show(T + 30 * MIN, "Match")]);
  assert.deepEqual(joinVisits(here, copy).guide!.channels[0].events.map((e) => e.title), ["News", "Match"]);
  const { rows, unread } = readCopy(file({ visits: [here, visit(T, [{ at: T, title: "No end" }])] }));
  assert.deepEqual([rows.visits, unread], [[here], 1]);
});

test("aircraft on short waves in both, known by different names there", () => {
  const plane = (p: object, last: number) => ({ icao: null, flight: null, reg: null, lat: null, lon: null, there: null, station: 7, first: T, last, ...p });
  const station = (id: number, last: number) => ({ id, name: null, channels: [8.942e6], last });
  const visit = (hfdl: object) => ({ id: T, start: T, last: T, hfdl }) as unknown as Visit;
  const here = visit({ bursts: 3, stations: [station(7, T)], aircraft: [plane({ icao: "abcdef", flight: "XY0123" }, T + MIN)], messages: [] });
  const copy = visit({ bursts: 5, stations: [station(3, T + MIN), station(7, T + MIN)], aircraft: [plane({ flight: "XY0123" }, T), plane({ reg: "G-ABCD" }, T)], messages: [] });
  const v = joinVisits(here, copy).hfdl!;
  assert.deepEqual([v.bursts, v.stations.map((s) => s.id).sort()], [5, [3, 7]]);
  assert.deepEqual(v.aircraft.map((a) => a.icao ?? a.reg), ["abcdef", "G-ABCD"]);
  const { rows, unread } = readCopy(file({ visits: [here, visit({ bursts: 1, stations: [], aircraft: [{ last: "yesterday" }], messages: [] })] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("aircraft by satellite in both, the registration from one of them", () => {
  const plane = (icao: string, reg: string | null, last: number) => ({ icao, reg, station: 68, first: T, last });
  const visit = (aero: object) => ({ id: T, start: T, last: T, aero }) as unknown as Visit;
  const here = visit({ satellite: null, stations: [{ id: 68, name: "Burum", channels: [1545.045e6], last: T }], aircraft: [plane("abc011", "OO-ZZZ", T)], messages: [] });
  const copy = visit({ satellite: -54, stations: [{ id: 68, name: "Burum", channels: [1545.18e6], last: T + MIN }], aircraft: [plane("abc011", null, T + MIN), plane("abc012", null, T)], messages: [] });
  const v = joinVisits(here, copy).aero!;
  assert.deepEqual([v.satellite, v.stations.map((s) => s.channels)], [-54, [[1545.045e6, 1545.18e6]]]);
  assert.deepEqual(v.aircraft.map((a) => [a.icao, a.reg, a.last]), [["abc011", "OO-ZZZ", T + MIN], ["abc012", null, T]]);
  assert.deepEqual(joinVisits(visit({ ...here.aero }), { id: T, start: T, last: T } as Visit).aero, here.aero);
  const { rows, unread } = readCopy(file({ visits: [here, visit({ satellite: null, stations: [], aircraft: [{ icao: 7, last: T }], messages: [] })] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("time signals in both: the later word of each station", () => {
  const station = (id: string, unix_s: number, last: number) => ({ id, hz: 60e3, unix_s, offset_min: 0, summer: false, change: false, leap: false, dut1_ms: null, last });
  const visit = (...timecode: object[]) => ({ id: T, start: T, last: T, timecode }) as unknown as Visit;
  const here = visit(station("MSF", 120, T + MIN), station("DCF77", 60, T));
  const copy = visit(station("MSF", 60, T), station("DCF77", 120, T + MIN), station("JJY", 60, T));
  assert.deepEqual(joinVisits(here, copy).timecode!.map((s) => [s.id, s.unix_s]).sort(), [["DCF77", 120], ["JJY", 60], ["MSF", 120]]);
  const { rows, unread } = readCopy(file({ visits: [here, visit({ id: "MSF", hz: 60e3, last: T })] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("NAVTEX in both: a message once, its better copy", () => {
  const m = (id: string | null, text: string, last: number, lost: number, whole = true) => ({ hz: 518e3, id, text, at: last - 1000, last, chars: 40, lost, whole });
  const visit = (...navtex: object[]) => ({ id: T, start: T, last: T, navtex }) as unknown as Visit;
  const here = visit(m("FA12", "GOOD", T, 0), m(null, "END", T, 0, false));
  const copy = visit(m("FA12", "G*OD", T + MIN, 1), m("FE34", "ALSO", T + 2 * MIN, 0));
  assert.deepEqual(joinVisits(here, copy).navtex!.map((x) => [x.id, x.text, x.last]), [["FE34", "ALSO", T + 2 * MIN], ["FA12", "GOOD", T + MIN], [null, "END", T]]);
  const { rows, unread } = readCopy(file({ visits: [here, visit({ id: "FA12", last: T })] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("SafetyNET in both: a message once, its whole copy", () => {
  const m = (id: number, text: string, last: number, whole = true) => ({ hz: 1541.45e6, region: 1, id, kind: "warning", priority: 1, area: { shape: "circle", lat: 10, lon: -20, nm: 100 }, text, at: last - 1000, last, whole });
  const visit = (...safetynet: object[]) => ({ id: T, start: T, last: T, safetynet }) as unknown as Visit;
  const here = visit(m(7, "GALE", T));
  const copy = visit(m(7, "GALE […]", T + MIN, false), m(8, "ALSO", T + 2 * MIN));
  assert.deepEqual(joinVisits(here, copy).safetynet!.map((x) => [x.id, x.text, x.last]), [[8, "ALSO", T + 2 * MIN], [7, "GALE", T + MIN]]);
  // an area that no page could draw
  const { rows, unread } = readCopy(file({ visits: [here, visit({ ...m(9, "BAD", T), area: { shape: "circle", lat: 10 } })] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("radio amateurs in both: a station once, with what the later one lacks", () => {
  const s = (call: string, last: number, locator: string | null) => ({ call, mode: "ft8", hz: 14_074e3, db: -10, locator, power: null, text: null, first: last - 1000, last });
  const visit = (...hams: object[]) => ({ id: T, start: T, last: T, hams }) as unknown as Visit;
  const here = visit(s("K1ABC", T, "FN42"));
  const copy = visit(s("K1ABC", T + MIN, null), s("G0XYZ", T, null));
  assert.deepEqual(joinVisits(here, copy).hams!.map((x) => [x.call, x.locator, x.first, x.last]), [["K1ABC", "FN42", T - 1000, T + MIN], ["G0XYZ", null, T - 1000, T]]);
  const { rows, unread } = readCopy(file({ visits: [here, visit({ call: "K1ABC", last: T })] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("weather reports in both: the latest of each station", () => {
  const report = (station: string, time: number, temp_c: number) => ({ station, ship: false, time, last: time, temp_c });
  const visit = (...weather: object[]) => ({ id: T, start: T, last: T, weather }) as unknown as Visit;
  const [here, copy] = [visit(report("10999", T, 2), report("12699", T + MIN, 4)), visit(report("10999", T + MIN, 3), report("12699", T, 5))];
  assert.deepEqual(joinVisits(here, copy).weather!.map((r) => [r.station, r.temp_c]), [["10999", 3], ["12699", 4]]);
  const { rows, unread } = readCopy(file({ visits: [here, visit({ station: 10999, ship: false, time: T, last: T })] }));
  assert.deepEqual([rows.visits.length, unread], [1, 1]);
});

test("a device heard here and in the copy is one", () => {
  const d = (last: number, count: number) => ({ key: "a", last, count });
  assert.deepEqual(joined(d(T, 1), d(T + 1, 5)), d(T + 1, 5));
  assert.deepEqual(joined(d(T + 1, 5), d(T, 1)), d(T + 1, 5));
  assert.deepEqual(joined(undefined, d(T, 1)), d(T, 1));
});
