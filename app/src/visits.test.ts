// node --experimental-strip-types --test src/visits.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { latestOnAir, recordingKey, SAME_PLACE_M, VISIT_GAP_MS, visitFor, visitName, type Visit } from "./visits.ts";

const NOW = Date.UTC(2026, 11, 9, 22, 0);
const HOUR = 3_600_000;
const at = (lat: number, lon: number, accuracy = 30) => ({ lat, lon, accuracy, time: NOW });
const WARSAW = at(52.23, 21.01);
const KRAKOW = at(50.06, 19.94);

const visit = (id: number, hoursAgo: number, extra: Partial<Visit> = {}): Visit => ({
  id,
  start: NOW - (hoursAgo + 1) * HOUR,
  last: NOW - hoursAgo * HOUR,
  ...extra,
});

test("the first scan ever begins a visit", () => {
  assert.equal(visitFor([], null, null, NOW), null);
  assert.equal(visitFor([], null, WARSAW, NOW), null);
});

test("without a location: goes on after a short break, begins another after a long one", () => {
  const v = visit(1, 2);
  assert.equal(visitFor([v], v, null, NOW), v);
  const old = visit(2, VISIT_GAP_MS / HOUR + 1);
  assert.equal(visitFor([old], old, null, NOW), null);
});

test("another city begins another visit, even minutes later", () => {
  const v = visit(1, 0.1, { place: WARSAW });
  assert.equal(visitFor([v], v, KRAKOW, NOW), null);
});

test("the same place goes on, however long ago", () => {
  const v = visit(1, 500, { place: WARSAW });
  assert.equal(visitFor([v], v, at(52.231, 21.012), NOW), v);
});

test("back in a place listened to before: its latest visit", () => {
  const first = visit(1, 300, { place: WARSAW });
  const second = visit(2, 200, { place: WARSAW });
  const away = visit(3, 20, { place: KRAKOW });
  assert.equal(visitFor([first, second, away], away, WARSAW, NOW), second);
});

test("a visit begun before the location was known goes on when it was lately, not when it was long ago", () => {
  const fresh = visit(1, 1);
  assert.equal(visitFor([fresh], fresh, WARSAW, NOW), fresh);
  const old = visit(2, 100);
  assert.equal(visitFor([old], old, WARSAW, NOW), null);
});

test("a visit the user began or came back to stays, whatever the place and time say", () => {
  const home = visit(1, 400, { place: WARSAW });
  const chosen = visit(2, 400, { place: KRAKOW, opened: NOW - HOUR });
  assert.equal(visitFor([home, chosen], chosen, WARSAW, NOW), chosen);
  // a new one in the very same place
  const fresh = visit(3, 0, { place: WARSAW, opened: NOW });
  assert.equal(visitFor([home, fresh], fresh, WARSAW, NOW), fresh);
  // for a while: the choice is about this sitting
  const stale = { ...chosen, opened: NOW - VISIT_GAP_MS - 1 };
  assert.equal(visitFor([home, stale], stale, WARSAW, NOW), home);
});

test("one with nothing heard yet gives way to a known place, and is the new one elsewhere", () => {
  // the page opens before the location is known: the long silence begins a visit, then the fix says it is home
  const home = visit(1, 12, { place: WARSAW });
  const blank = visit(2, 0);
  assert.equal(visitFor([home, blank], blank, WARSAW, NOW, true), home);
  assert.equal(visitFor([home, blank], blank, KRAKOW, NOW, true), blank);
  assert.equal(visitFor([home, blank], blank, null, NOW, true), blank);
});

test("an imprecise position is given the benefit of the doubt", () => {
  const v = visit(1, 100, { place: WARSAW });
  const off = (SAME_PLACE_M + 2_000) / 111_000; // degrees north
  assert.equal(visitFor([v], v, at(WARSAW.lat + off, WARSAW.lon), NOW), null);
  assert.equal(visitFor([v], v, at(WARSAW.lat + off, WARSAW.lon, 3_000), NOW), v);
});

test("named by the user, or by when it was", () => {
  assert.equal(visitName({ id: 1, start: NOW, last: NOW, name: "Home" }), "Home");
  const thisYear = visitName({ id: 1, start: NOW, last: NOW + HOUR }, NOW);
  assert.ok(!thisYear.includes("2026"), thisYear);
  assert.ok(visitName({ id: 1, start: NOW, last: NOW + HOUR }, NOW + 400 * 24 * HOUR).includes("2026"));
});

test("what is heard on the air never goes to a recording's visit", () => {
  const home = visit(1, 3, { place: WARSAW });
  const file = visit(2, 0.1, { recording: "made up|1000", name: "made up", place: WARSAW });
  assert.equal(latestOnAir([home, file]), home);
  assert.equal(latestOnAir([file]), null);
  assert.equal(visitFor([home, file], latestOnAir([home, file]), WARSAW, NOW), home);
  assert.equal(visitFor([home, file], null, WARSAW, NOW), home);
  assert.equal(visitFor([file], latestOnAir([file]), WARSAW, NOW), null);
});

test("a recording is told by its name and size", () => {
  const key = (name: string, size: number) => recordingKey({ name, samples: { size } });
  assert.equal(key("made up", 1000), key("made up", 1000));
  assert.notEqual(key("made up", 1000), key("made up", 2000));
  assert.notEqual(key("made up", 1000), key("another", 1000));
});
