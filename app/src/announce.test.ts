// node --experimental-strip-types --test src/announce.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { COMING, NEWS_AGAIN_MS, readNow, readPicked } from "./announce.ts";
import { kindLabel, kindsIn } from "./kinds.ts";

test("a picked kind is news the first time, and again after a long silence", () => {
  let picked = readPicked('{"radiosonde":0}');
  const heard = (kinds: string[], at: number) => {
    const r = readNow(picked, kinds, at);
    picked = r.picked;
    return r.news;
  };
  const t0 = 1.8e12;
  assert.deepEqual(heard(["radiosonde", "ais"], t0), ["radiosonde"]);
  // it is still there: every reading puts the next news off
  for (let k = 1; k <= 5; k++) assert.deepEqual(heard(["radiosonde"], t0 + k * (NEWS_AGAIN_MS - 1)), []);
  assert.deepEqual(heard(["radiosonde"], t0 + 7 * NEWS_AGAIN_MS), ["radiosonde"]);
});

test("nobody asked: nothing changes", () => {
  const picked = readPicked(null);
  assert.equal(readNow(picked, ["adsb"], 1).picked, picked);
});

test("only kinds on offer come back from storage", () => {
  assert.deepEqual(readPicked('{"adsb":5,"gone":7,"ais":"x"}'), { adsb: 5 });
  assert.deepEqual([readPicked("nonsense"), readPicked("null")], [{}, {}]);
});

test("every kind on offer has a name", () => {
  for (const k of COMING) assert.notEqual(kindLabel(k), k);
});

test("a capture tells of the devices beside the signal too", () => {
  const classification = { class: "lora", family: "data", confidence: 0.98, evidence: [] };
  assert.deepEqual(kindsIn({ classification, ism: [{ model: "FANET" }, { model: "Nexus-TH" }] }), ["lora", "fanet", "ism_device"]);
});
