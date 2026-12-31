// node --experimental-strip-types --test src/geosat.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { geosatName, geosatOf, isGeosat, mergeGeosat, pictureOfGeosat, productName } from "./geosat.ts";
import { pictureKey } from "./pictures.ts";
import type { GeosatProduct, GeosatReport, GeosatSummary } from "./radio/protocol.ts";

const T = Date.UTC(2026, 11, 1, 12);
const product = (more: Partial<GeosatProduct> = {}): GeosatProduct => ({ kind: "picture", code: "CMIP", satellite: "GOES-19", region: "disk", sector: null, channel: 13, um: 10.3, ...more });
const report = (more: Partial<GeosatReport> = {}): GeosatReport => ({ mode: "goes_hrit", name: "GOES HRIT", satellite: null, spacecraft: null, frames: 70, fill: 0, corrected: 0, products: [], offset_hz: 0, seconds: 1.5, ...more });
const summary = (more: Partial<GeosatSummary> = {}): GeosatSummary => ({
  mode: "goes_hrit", satellite: "GOES-19", spacecraft: 19, frames: 500, fill: 0, corrected: 0, packets: 10, broken: 0, live: true, mer_db: 12, products: [], pictures: [], texts: [], seconds: 60, ...more,
});
const picture = (id: number, at_s: number) => ({ id, product: product(), time_ms: T - 600_000, width: 1808, height: 1808, sent_width: 5424, sent_height: 5424, lines: 100, open: true, whole: false, at_s, last_s: at_s + 5 });

test("a capture that read no file's name doesn't take away what is known", () => {
  const first = mergeGeosat(undefined, report({ satellite: "GOES-19", spacecraft: 19, products: [product()] }), T);
  const then = mergeGeosat(first, report(), T + 60_000);
  assert.deepEqual([then.satellite, then.spacecraft, then.files, then.at], ["GOES-19", 19, [{ ...product(), at: T }], T + 60_000]);
  assert.deepEqual([geosatName(then), geosatName(mergeGeosat(undefined, report({ mode: "gk2a_lrit" }), T))], ["GOES-19", "GK-2A"]);
});

test("a session's files and texts are kept once each, the latest first", () => {
  const heard = { files: 3, last_s: 20, locked: false, unread: false };
  const text = { name: "A_WXYZ01", text: "FINE", at_s: 12 };
  const s = summary({ products: [{ ...product(), ...heard }, { ...product({ channel: 2, um: 0.64 }), ...heard, last_s: 30 }], texts: [text] });
  const once = geosatOf(s, T, undefined, T + 40_000)!;
  assert.deepEqual(once.files.map((f) => [f.channel, f.at]), [[2, T + 30_000], [13, T + 20_000]]);
  // the same summary comes again with everything in it, and a card is saved more than once a session
  const twice = geosatOf({ ...s, texts: [text, { ...text, at_s: 35 }] }, T, once, T + 50_000)!;
  assert.deepEqual([twice.files, twice.texts.map((t) => t.at)], [once.files, [T + 35_000, T + 12_000]]);
  assert.equal(geosatOf(summary({ mode: null }), T, once, T), null);
});

test("what a file shows is said in words where they are known", () => {
  const names = [product(), product({ region: "conus", um: 0.64 }), product({ region: "mesoscale", sector: 2 }), product({ code: "RRQPE", um: null, channel: null }), product({ code: "XYZ", region: null, um: null, channel: null })].map(productName);
  assert.deepEqual(names, ["Whole Earth, 10.3 µm", "United States, 0.64 µm", "Close-up 2, 10.3 µm", "Whole Earth, rain", "XYZ"]);
});

test("each picture of a session has a place of its own among the visit's, and keeps it as it grows", () => {
  const [a, b] = [picture(1, 3.001), picture(2, 3.002)].map((p) => pictureOfGeosat(p, 1694.1e6, T));
  assert.notEqual(pictureKey(a), pictureKey(b));
  assert.equal(pictureKey(pictureOfGeosat({ ...picture(1, 3.001), lines: 900, last_s: 60 }, 1694.1e6, T)), pictureKey(a));
  assert.deepEqual([a.from, a.taken, a.last], ["GOES-19", T - 600_000, T + 8_001]);
});

test("a capture of its own goes to what is as wide as their fast modes", () => {
  const s = (mhz: number, width: number, kind = "continuous") => ({ freq: mhz * 1e6, freq_lo: mhz * 1e6 - width / 2, freq_hi: mhz * 1e6 + width / 2, kind });
  assert.deepEqual([s(1694.1, 1.1e6), s(1691, 1.6e6), s(1692.14, 180e3), s(1680, 1e6, "bursts"), s(1745, 1.1e6), s(1700, 10e6)].map(isGeosat), [true, true, false, false, false, false]);
});
