// node --experimental-strip-types --test src/short-waves.test.ts
// Short waves on radios whose tuner starts above them: an RTL-SDR Blog V3 that samples its antenna without the tuner,
// and any radio behind a converter. Against made-up radios; skipped until the WASM module is built.
import assert from "node:assert/strict";
import { test } from "node:test";

import type { FromRadio, ScanSettings, ToRadio } from "./radio/protocol.ts";
import type { ShortWaves } from "./radio/spec.ts";
import { FakeRtlSdr } from "./testing/fake-rtlsdr.ts";
import { noWasm, WorkerHost } from "./testing/worker-host.ts";

const scan = (loMhz: number, hiMhz: number): ToRadio => ({
  type: "scan",
  settings: { loMhz, hiMhz, binHz: 100_000, hackrf: { lna: 24, vga: 16, amp: false, auto: true }, rtlGain: null } as ScanSettings,
});

type Row = Extract<FromRadio, { type: "row" }>;
type Grid = { startHz: number; binHz: number };

const within = (row: Row, grid: Grid, lo: number, hi: number) =>
  [...row.row].filter((_, i) => {
    const hz = grid.startHz + (i + 0.5) * grid.binHz;
    return hz > lo * 1e6 && hz < hi * 1e6;
  });

/** The mean of a row over some MHz, dB. */
function over(row: Row, grid: Grid, lo: number, hi: number): number {
  const bins = within(row, grid, lo, hi);
  return bins.reduce((a, b) => a + b, 0) / bins.length;
}

test("short waves", { skip: noWasm }, async (t) => {
  const h = new WorkerHost();
  await h.start(() => import("./radio/rtlsdr.worker.ts"));

  const plug = async (shortWaves: ShortWaves | undefined) => {
    const stick = new FakeRtlSdr(h.clock);
    h.plug(stick);
    h.posts.length = 0;
    h.send({ type: "open", vendorId: stick.vendorId, productId: stick.productId, serial: stick.serialNumber, shortWaves } as ToRadio);
    return { stick, opened: await h.post("opened") };
  };
  const sweep = async (lo: number, hi: number) => {
    h.send(scan(lo, hi));
    const { grid } = await h.post("grid");
    return { grid, row: await h.post("row", 60_000, (m) => !m.partial) };
  };
  const capture = async (id: number, centerHz: number) => {
    h.send({ type: "capture", id, centerHz, sampleRate: 2_280_000, seconds: 0.2 } as ToRadio);
    return h.post("capture");
  };
  const close = async () => {
    h.send({ type: "close" });
    await h.post("closed");
    assert.deepEqual(h.posts.filter((m) => m.type === "error"), []);
  };

  await t.test("a stick by itself has none", async () => {
    const { opened } = await plug(undefined);
    assert.deepEqual([opened.minHz, opened.gap], [24e6, undefined]);
    await close();
  });

  await t.test("a Blog V3 takes them without its tuner, which is there again from 24 MHz", async () => {
    const { stick, opened } = await plug("direct");
    assert.deepEqual([opened.minHz, opened.maxHz, opened.gap], [0.5e6, 1766e6, [14.4e6, 24e6]]);
    stick.loudness = (hz) => (hz > 8e6 && hz < 11e6 ? 40 : hz > 25e6 && hz < 27e6 ? 20 : 4);
    const { grid, row } = await sweep(2, 40);
    assert.ok(over(row, grid, 8.5, 10.5) - over(row, grid, 3, 6) > 15, "what is on 9.5 MHz shows there");
    assert.ok(over(row, grid, 25.5, 26.5) - over(row, grid, 30, 38) > 8, "and on 26 MHz");
    // the part between is not received
    assert.ok(within(row, grid, 14.5, 23.9).every(Number.isNaN));

    // a stream takes the converter's own gain, the sweep does not
    let c = await capture(1, 7.1e6);
    assert.ok(Math.abs(c.centerHz - 7.1e6) < 10 && stick.direct && stick.digitalGain, "7.1 MHz");
    assert.ok(Math.abs(stick.frequency - 7.1e6) < 10);
    c = await capture(2, 26e6);
    assert.ok(!stick.direct && !stick.digitalGain && Math.abs(stick.frequency - 26e6) < 1000, "26 MHz by the tuner");
    c = await capture(3, 100e6);
    assert.ok(!stick.direct && stick.gain > 30, `100 MHz: gain ${stick.gain}`);
    c = await capture(4, 14.1e6);
    assert.ok(stick.direct && Math.abs(stick.frequency - 14.1e6) < 10, "14.1 MHz");

    // and back to the sweep
    h.posts.length = 0;
    await h.post("row", 60_000, (m) => !m.partial);
    const again = await h.post("row", 60_000, (m) => !m.partial);
    assert.ok(Math.abs(over(again, grid, 3, 6) - over(row, grid, 3, 6)) < 1, "on the scale it had");
    assert.ok(Math.abs(over(again, grid, 30, 38) - over(row, grid, 30, 38)) < 3);
    await close();
  });

  await t.test("behind a converter it tunes higher by what that adds", async () => {
    const { stick, opened } = await plug(125e6);
    assert.deepEqual([opened.minHz, opened.maxHz, opened.gap], [0.5e6, 60e6, undefined]);
    stick.loudness = (hz) => (hz > 133e6 && hz < 136e6 ? 30 : 4);
    const { grid, row } = await sweep(2, 45); // another range, for a grid of its own
    assert.ok(over(row, grid, 8.5, 10.5) - over(row, grid, 3, 6) > 12, "what comes at 134.5 MHz is on 9.5");
    const c = await capture(5, 7.1e6);
    assert.ok(Math.abs(c.centerHz - 7.1e6) < 1000, `${c.centerHz}`);
    assert.ok(Math.abs(stick.frequency - 132.1e6) < 1000, `${stick.frequency}`);
    await close();
  });
});
