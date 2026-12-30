import assert from "node:assert/strict";
import { test } from "node:test";

import { readCopy } from "./copy.ts";
import type { SstvSummary } from "./radio/protocol.ts";
import { sstvPictures } from "./radio/sessions.ts";
import { joinSstv, sstvStops, stopName, type SstvPicture } from "./sstv.ts";

const T = Date.UTC(2026, 11, 30, 12);
const picture = (over: Partial<SstvPicture>): SstvPicture => ({ at: T, last: T + 36_000, hz: 145.8e6, mode: "Robot 36", image: "data:image/jpeg;base64,AAAA", width: 320, rows: 240, ...over });

test("the stops of a radio: a band in one stream where it is wide enough", () => {
  assert.deepEqual(sstvStops({ minHz: 1e6, maxHz: 6e9 }), [145.16e6, 14.332e6, 21.44e6, 28.78e6, 7.1155e6, 3.799e6, 433.5e6]);
  assert.deepEqual(sstvStops({ minHz: 24e6, maxHz: 1766e6 }), [145.16e6, 28.78e6, 433.5e6]);
  const narrow = sstvStops({ minHz: 9e3, maxHz: 260e6, gap: [31e6, 60e6] }, 400e3);
  assert.deepEqual(narrow.slice(0, 2), [144.6e6, 145.66e6]);
  assert.deepEqual([stopName(145.16e6, [145.16e6, 14.332e6]), stopName(144.6e6, narrow), stopName(14.332e6, narrow)], ["2 m", "2 m (144.6 MHz)", "20 m"]);
});

test("a picture saved while it was coming gives way to the whole one", () => {
  const [half, whole] = [picture({ rows: 90, last: T + 14_000 }), picture({ at: T + 20 })];
  assert.deepEqual(joinSstv([half], [whole]), [whole]);
  assert.deepEqual(joinSstv([whole], [half]), [whole]);
  const [other, later] = [picture({ hz: 145.5e6 }), picture({ at: T + 46_000 })];
  assert.deepEqual(joinSstv([whole], [other, later]).map((p) => [p.at, p.hz]), [[T + 46_000, 145.8e6], [T + 20, 145.8e6], [T, 145.5e6]]);
});

test("from a copy only pictures that the app drew", () => {
  const visit = (sstv: unknown) => ({ id: T, start: T, last: T, sstv });
  const read = (sstv: unknown) => readCopy(JSON.stringify({ format: "sdretriever-inventory/5", visits: [visit(sstv)] }));
  assert.equal(read([picture({}), picture({ image: "https://example.com/x.jpg" })]).rows.visits[0].sstv!.length, 1);
  assert.equal(read([{ image: 1 }]).unread, 1);
});

test("a session sends a picture as it grows, and once more when it has ended", () => {
  let [rows, over, seconds] = [0, false, 0];
  const heard = sstvPictures(145.16e6);
  const listener = {
    seconds: () => seconds,
    summary: (): SstvSummary => ({ pictures: [{ id: 1, hz: 145.8e6, mode: "Robot 36", width: 2, rows, height: 240, header: true, over, db: 20, at_s: 1 }] }),
    picture: () => new Uint8Array(rows * 2 * 4),
  };
  const at = (s: number, r: number, end = false) => {
    [seconds, rows, over] = [s, r, end];
    const m = heard(listener);
    return m.type === "sstv" ? m.drawn.map((d) => d.picture.height) : null;
  };
  assert.deepEqual([at(1, 0), at(2, 6), at(3, 12), at(4, 18), at(5, 18), at(37, 240), at(38, 240, true), at(39, 240, true)], [[], [6], [], [18], [], [240], [240], []]);
});
