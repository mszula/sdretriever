// node --experimental-strip-types --test src/fax.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { FAX_HZ, faxQuietS, faxStops } from "./fax.ts";
import { chartOf, isPictureUrl, pictureKey, rgbaOf, sentAsSound } from "./pictures.ts";
import type { FaxSummary } from "./radio/protocol.ts";
import { faxCharts } from "./radio/sessions.ts";

type Chart = FaxSummary["pictures"][number];
const chart = (c: Partial<Chart>): Chart => ({ id: 1, hz: 7880e3, at_s: 12.5, last_s: 72.5, width: 4, lines: 2, lines_a_minute: 120, open: true, whole: false, ...c });

test("the stops of a wide radio and of a narrow one take in every station, off the middle", () => {
  const all = { minHz: 1e6, maxHz: 6e9 };
  const hf = { minHz: 10e3, maxHz: 260e6, gap: [31e6, 60e6] as [number, number] };
  assert.deepEqual([...FAX_HZ], [...FAX_HZ].sort((a, b) => a - b));
  for (const [r, width, takes] of [[all, undefined, 2e6], [hf, 400e3, 432e3]] as const) {
    const stops = faxStops(r, width);
    // what the decoder takes of a stream (Listener::new)
    for (const hz of FAX_HZ) assert.ok(stops.some((s) => Math.abs(s - hz) < 0.46 * takes), `${hz}`);
    for (const s of stops) for (const hz of FAX_HZ) assert.ok(Math.abs(s - hz) > 2e3, `${s} on ${hz}`);
  }
  assert.ok(faxStops(all).length <= 12 && Math.abs(faxStops(all)[0] - 8e6) < 1.5e6);
  assert.deepEqual(faxStops({ minHz: 24e6, maxHz: 1766e6 }), []);
});

test("a monitor stays longer where a chart came", () => {
  assert.ok(faxQuietS({ on_air: [], pictures: [chart({})] }) > 3 * faxQuietS({ on_air: [], pictures: [] }));
});

test("a chart keeps its name while it grows", () => {
  const T = 1_796_212_800_000;
  const now = chartOf(chart({}), T);
  assert.deepEqual([now.at, now.last, now.whole], [T + 12_500, T + 72_500, false]);
  assert.equal(pictureKey(chartOf(chart({ last_s: 600, lines: 900, open: false, whole: true }), T)), pictureKey(now));
});

test("a chart is sent when it has grown, and once more when it is over", () => {
  let pictures = [chart({})];
  const drawn: number[] = [];
  const f = { summary: () => ({ on_air: [], pictures }), seconds: () => 1, picture: (id: number) => (drawn.push(id), new Uint8Array(8)) };
  const charts = faxCharts(7.9e6);
  const sent = () => {
    const m = charts(f);
    return m.type === "fax" ? m.images.map((i) => [i.id, i.width, i.height]) : null;
  };
  assert.deepEqual(sent(), [[1, 4, 2]]);
  // not again at once
  pictures = [chart({ lines: 3 })];
  assert.deepEqual(sent(), []);
  pictures = [chart({ lines: 3, open: false })];
  assert.equal(sent()?.length, 1);
  assert.deepEqual(sent(), []);
  assert.deepEqual(drawn, [1, 1]);
});

test("a picture sent as sound keeps its name too, and is no chart", () => {
  const p = { id: 1, mode: "Martin 1", width: 320, height: 90, age_s: 40, open: true, whole: false };
  const T = 1_796_212_800_000;
  const now = sentAsSound(p, 14.23e6, T);
  assert.deepEqual([now.at, now.mode, now.height, now.whole], [T, "Martin 1", 90, false]);
  assert.equal(pictureKey(sentAsSound({ ...p, height: 256, open: false, whole: true }, 14.23e6, T)), pictureKey(now));
  assert.notEqual(pictureKey({ ...now, kind: "fax" }), pictureKey(now));
});

test("shades of grey, and what may go on the page", () => {
  assert.deepEqual([...rgbaOf({ width: 2, height: 1, grey: Uint8Array.of(0, 200) }).rgba], [0, 0, 0, 255, 200, 200, 200, 255]);
  assert.ok(isPictureUrl("data:image/webp;base64,UklGRg=="));
  for (const x of ["https://example.com/a.webp", "data:text/html;base64,PGI+", "data:image/svg+xml;base64,PHN2Zz4=", 'data:image/png;base64,AA" onerror="x', null]) assert.ok(!isPictureUrl(x), String(x));
});
