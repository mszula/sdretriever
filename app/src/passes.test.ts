// node --experimental-strip-types --test src/passes.test.ts
// Passes of satellites: the place as people type it, what is asked of CelesTrak and when that stops, and the list.
import assert from "node:assert/strict";
import { test } from "node:test";

import { loadElements, lookNow, madeUp, madeUpSky, nextPasses, NO_PLAN, readPlace, readPlan, satellite, SATELLITES } from "./passes.ts";

const NOW = Date.UTC(2026, 11, 30, 12, 7);
const HERE = { lat: 51.5, lon: 0 };
const HEAD = "OBJECT_NAME,OBJECT_ID,EPOCH,MEAN_MOTION,ECCENTRICITY,INCLINATION,RA_OF_ASC_NODE,ARG_OF_PERICENTER,MEAN_ANOMALY,EPHEMERIS_TYPE,CLASSIFICATION_TYPE,NORAD_CAT_ID,ELEMENT_SET_NO,REV_AT_EPOCH,BSTAR,MEAN_MOTION_DOT,MEAN_MOTION_DDOT";
const row = (id: string) => `${HEAD}\nX,2023-091A,2026-12-30T08:09:48.686112,14.24,.0003,98.5,55,334,25,0,U,${id},999,1,.4E-5,0,0\n`;

test("a place as people write it", () => {
  for (const t of ["51.5, 0.5", "51.5 0.5", "51.5,0.5", " 51,5 0,5 ", "51,5; 0,5", "51,5, 0,5"]) assert.deepEqual(readPlace(t), { lat: 51.5, lon: 0.5 }, t);
  assert.deepEqual(readPlace("-33, 151"), { lat: -33, lon: 151 });
  assert.deepEqual(readPlace("JO01"), { lat: 51.5, lon: 1 });
  // two numbers or one with a decimal comma
  for (const t of ["", "51,5", "51.5", "95, 0", "10, 190", "somewhere", "51.5, 0, 3"]) assert.equal(readPlace(t), null, t);
});

test("CelesTrak is told which satellites and nothing else", async () => {
  const asked: string[] = [];
  const got = await loadElements(async (url) => {
    asked.push(url);
    return { ok: true, status: 200, text: async () => row(url.split("CATNR=")[1]) };
  });
  assert.deepEqual(asked, SATELLITES.map((s) => `https://celestrak.org/NORAD/elements/gp.php?FORMAT=csv&CATNR=${s.id}`));
  assert.deepEqual(got.map((e) => e.id), SATELLITES.map((s) => s.id));
});

test("after a refusal nothing more is asked", async () => {
  let asked = 0;
  const refusing = async () => ({ ok: ++asked < 2, status: asked < 2 ? 200 : 403, text: async () => row("57166") });
  await assert.rejects(loadElements(refusing), /403/);
  assert.equal(asked, 2);
  await assert.rejects(loadElements(async () => ({ ok: true, status: 200, text: async () => "No GP data found" })));
});

test("the plan from the browser, whatever is in there", () => {
  assert.deepEqual(readPlan(null), NO_PLAN);
  assert.deepEqual(readPlan("{broken"), NO_PLAN);
  assert.deepEqual(readPlan('{"on":1,"auto":"yes","place":7,"elements":{},"at":"x"}'), NO_PLAN);
  const plan = { on: true, auto: true, place: "JO01", elements: [madeUp(57166, HERE, NOW)], at: NOW };
  assert.deepEqual(readPlan(JSON.stringify(plan)), plan);
});

test("a made-up satellite passes right overhead when it should", () => {
  for (const place of [HERE, { lat: -33, lon: 151 }]) {
    for (const { id } of SATELLITES) {
      const at = NOW + 40 * 60_000;
      const [first] = nextPasses([madeUp(id, place, at)], place, NOW);
      assert.ok(Math.abs(first.top - at) < 60_000 && first.el > 75, `${id}: ${first.top - at} ms, ${first.el}°`);
    }
  }
});

test("the passes of a day in order, those that are over left out", () => {
  const sky = madeUpSky(HERE, NOW);
  const all = nextPasses(sky, HERE, NOW);
  assert.ok(all.every((p, i) => p.set > NOW && p.el >= 15 && p.rise < NOW + 86_400_000 && (!i || p.rise >= all[i - 1].rise)));
  // one is on now, and can be seen where the list says
  assert.equal(all[0].satellite, satellite(57166));
  assert.ok(all[0].rise < NOW && lookNow(sky, 57166, HERE, NOW)!.el > 5);
  const later = nextPasses(sky, HERE, all[0].set + 1000);
  assert.ok(!later.some((p) => p.satellite === all[0].satellite && Math.abs(p.top - all[0].top) < 60_000));
  assert.equal(lookNow(sky, 1, HERE, NOW), null);
});
