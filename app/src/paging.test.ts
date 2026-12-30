// node --experimental-strip-types --test src/paging.test.ts
// What pagers, end-of-train devices and satellites add up to over captures.
import assert from "node:assert/strict";
import { test } from "node:test";

import { mergeEot, mergePager, pagerName } from "./paging.ts";
import { gnssName, gnssSystems, mergeGnss, mergeMeteor, mergeOrbcomm } from "./satellites.ts";
import type { EotUnit, PagerSummary } from "./radio/protocol.ts";

const summary = (o: Partial<PagerSummary>): PagerSummary => ({
  protocols: ["POCSAG"], rates: [1200], levels: null, words: 32, batches: 2, pages: 5, receivers: 4, tone: 1, numeric: 2, alpha: 2, other: 0, cycle: null, frame: null, seconds: 1.5, ...o,
});

test("a pager channel keeps its latest capture and counts the pages of all", () => {
  const first = mergePager(undefined, summary({}), 1000);
  const later = mergePager(first, summary({ pages: 3, receivers: 3 }), 2000);
  assert.deepEqual([later.pages, later.receivers, later.total, later.at], [3, 3, 8, 2000]);
  assert.equal(pagerName(later), "POCSAG 1200");
  assert.equal(pagerName(summary({ protocols: ["FLEX"], rates: [3200], levels: 4 })), "FLEX 3200/4");
});

test("an end-of-train device keeps its latest state, the others stay", () => {
  const unit = (o: Partial<EotUnit>): EotUnit => ({ unit: 23456, pressure_psi: 80, battery: "ok", charge_used_pct: 10, moving: false, marker_light: true, arming: null, turbine: false, packets: 1, first_s: 0.2, last_s: 0.2, ...o });
  const a = mergeEot(undefined, { units: [unit({}), unit({ unit: 777 })], packets: 2, seconds: 1.5 }, 10_000);
  const b = mergeEot(a, { units: [unit({ pressure_psi: 64, moving: true, last_s: 1.5 })], packets: 1, seconds: 1.5 }, 20_000);
  assert.equal(b.units.length, 2);
  const u = b.units.find((x) => x.unit === 23456)!;
  assert.deepEqual([u.pressure_psi, u.moving, u.packets, u.seen], [64, true, 2, 20_000]);
  assert.equal(b.units.find((x) => x.unit === 777)!.seen, 8700);
});

test("a satellite's channels and numbers add up over a pass", () => {
  const m = mergeMeteor(mergeMeteor(undefined, { frames: 3, corrected: 0, spacecraft: 57, channels: [5], apids: [64, 65], seconds: 1.5 }, 1), { frames: 2, corrected: 4, spacecraft: null, channels: [5], apids: [66, 64], seconds: 1.5 }, 2);
  assert.deepEqual([m.spacecraft, m.apids, m.frames], [57, [64, 65, 66], 2]);
  const o = mergeOrbcomm(mergeOrbcomm(undefined, { satellites: [41], packets: 40, messages: 12, ephemerides: 4, seconds: 1.5 }, 1), { satellites: [31], packets: 20, messages: 6, ephemerides: 2, seconds: 1.5 }, 2);
  assert.deepEqual(o.satellites, [31, 41]);
});

test("navigation satellites keep their systems apart, and results from before the others count as GPS's", () => {
  const old = { satellites: [{ prn: 12, cn0_db: 40, offset_hz: 0 }], seen: [12, 3], at: 1 };
  const g = mergeGnss(old, { satellites: [{ system: "galileo", prn: 12, cn0_db: 44, offset_hz: 9 }, { system: "beidou", prn: 23, cn0_db: 41, offset_hz: 9 }, { system: "gps", prn: 12, cn0_db: 39, offset_hz: 9 }] }, 2);
  assert.deepEqual(g.seen, ["C23", "E12", "G3", "G12"]);
  assert.deepEqual(g.satellites.map(gnssName), ["Galileo 12", "BeiDou 23", "GPS 12"]);
  assert.equal(gnssSystems(g.satellites), "GPS, Galileo, BeiDou");
  assert.equal(gnssSystems(old.satellites), "GPS");
});
