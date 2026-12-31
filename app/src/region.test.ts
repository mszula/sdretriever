// node --experimental-strip-types --test src/region.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { regionOfMcc } from "./countries.ts";
import { aprsHz, deemphasisUs, guessFromNetworks, guessFromTimeZone, setActiveRegion, tvChannelAt, tvChannelRecorded } from "./region.ts";

test("time zones", () => {
  const id = (z: string) => guessFromTimeZone(z).id;
  assert.equal(id("Europe/Warsaw"), "europe");
  assert.equal(id("Africa/Johannesburg"), "europe");
  assert.equal(id("Asia/Dubai"), "europe");
  assert.equal(id("Asia/Novosibirsk"), "europe");
  assert.equal(id("America/New_York"), "north_america");
  assert.equal(id("America/Mexico_City"), "north_america");
  assert.equal(id("America/Sao_Paulo"), "brazil");
  assert.equal(id("America/Argentina/Buenos_Aires"), "latin_america");
  assert.equal(id("America/Bogota"), "latin_america");
  assert.equal(id("Asia/Tokyo"), "japan");
  assert.equal(id("Asia/Shanghai"), "china");
  assert.equal(id("Asia/Taipei"), "taiwan");
  assert.equal(id("Asia/Seoul"), "korea");
  assert.equal(id("Australia/Sydney"), "australia");
  assert.equal(id("Pacific/Auckland"), "new_zealand");
  assert.equal(id("Asia/Bangkok"), "asia");
  assert.equal(guessFromTimeZone(undefined).source, "default");
});

test("networks outvote the time zone, by majority", () => {
  assert.equal(guessFromNetworks([]), null);
  assert.deepEqual(guessFromNetworks([260, 260, 262]), { id: "europe", country: 260, source: "network" });
  assert.equal(guessFromNetworks([310, 311, 310])?.id, "north_america");
  assert.equal(guessFromNetworks([901])?.id, undefined); // satellite networks name no country
  assert.equal(regionOfMcc(724), "brazil");
  assert.equal(regionOfMcc(425), "europe"); // Israel is in ITU Region 1
  assert.equal(regionOfMcc(502), "asia");
});

test("APRS channel by region and country", () => {
  setActiveRegion("europe", 260);
  assert.equal(aprsHz(), 144.8e6);
  setActiveRegion("north_america", 310);
  assert.equal(aprsHz(), 144.39e6);
  setActiveRegion("latin_america", 748); // Uruguay differs from its neighbours
  assert.equal(aprsHz(), 144.93e6);
  setActiveRegion("japan", 440);
  assert.equal(aprsHz(), 144.66e6);
});

test("FM's de-emphasis by region", () => {
  const at = (region: Parameters<typeof setActiveRegion>[0]) => {
    setActiveRegion(region, null);
    return deemphasisUs();
  };
  assert.deepEqual([at("europe"), at("japan"), at("australia")], [50, 50, 50]);
  assert.deepEqual([at("north_america"), at("brazil"), at("latin_america"), at("korea")], [75, 75, 75, 75]);
});

test("TV channels in each raster", () => {
  const at = (region: Parameters<typeof setActiveRegion>[0], mhz: number) => {
    setActiveRegion(region, null);
    return tvChannelAt(mhz * 1e6)?.name ?? null;
  };
  assert.equal(at("europe", 554), "31");
  assert.equal(at("europe", 570), "33");
  assert.equal(at("europe", 226.5), "12");
  assert.equal(at("north_america", 473), "14");
  assert.equal(at("north_america", 545), "26");
  assert.equal(at("north_america", 195), "10");
  assert.equal(at("japan", 557.143), "27");
  assert.equal(at("australia", 205.5), "9A");
  assert.equal(at("australia", 212.5), "10");
  assert.equal(at("australia", 529.5), "28");
  assert.equal(at("china", 474), "13");
  assert.equal(at("china", 610), "25");
  assert.equal(at("china", 586), null); // the gap between DS-24 and DS-25
  setActiveRegion("europe", null);
});

test("a recording at a TV channel's rate holds that channel, whatever the region", () => {
  setActiveRegion("europe", null);
  const at = (mhz: number, fs: number) => tvChannelRecorded(mhz * 1e6 - fs / 2, mhz * 1e6 + fs / 2);
  // an American channel, which Europe's raster would cut in two; the rate in a file's name is a whole number
  assert.deepEqual(at(605, 6_857_143), { centreHz: 605e6, widthHz: 6e6 });
  assert.deepEqual(at(658, 9_142_857), { centreHz: 658e6, widthHz: 8e6 });
  assert.deepEqual(at(177.5, 8e6), { centreHz: 177.5e6, widthHz: 7e6 });
  assert.equal(at(605, 10e6), null);
});
