// node --experimental-strip-types --test src/hackrf-pro.test.ts
// HackRF Pro in HackRF's worker, against a made-up one: from 0.1 MHz, with three gains of the LNA, and otherwise like the
// boards before it. What goes to a HackRF One is in hackrf-worker.test.ts. Skipped until the WASM module is built.
import assert from "node:assert/strict";
import { afterEach, before, test } from "node:test";

import type { DetectedSignal, FromRadio, HackrfGains, ScanSettings, ToRadio } from "./radio/protocol.ts";
import { FakeHackRf, PRO } from "./testing/fake-hackrf.ts";
import { noWasm, WorkerHost } from "./testing/worker-host.ts";

type Row = { row: Float32Array; startHz: number; binHz: number };

const skip = noWasm;
const ONE = 2;
const R9 = 4;
let host: WorkerHost;
let on: Awaited<ReturnType<typeof load>>;
const load = async () => ({
  dsp: await import("./dsp/pkg/sdretriever_dsp.js"),
  serve: (await import("./radio/hardware-radio.ts")).serve,
  HackrfRadio: (await import("./radio/hackrf-radio.ts")).HackrfRadio,
});

before(async () => {
  if (skip) return;
  host = new WorkerHost();
  await host.start(async () => {
    on = await load();
    on.serve(new on.HackrfRadio()); // starts the WASM module
  });
});

let inUse = false;
/** What went to the radio since it was plugged in: "in 19 0 20 1" is the LNA asked for 32 dB. */
let usb: string[] = [];
afterEach(() => (inUse ? unplug() : undefined));

async function unplug() {
  inUse = false;
  host.send({ type: "close" });
  await host.post("closed");
  assert.deepEqual(host.posts.filter((m) => m.type === "error"), []);
}

/** A board in a worker of its own, opened. */
async function plug(board: number) {
  if (inUse) await unplug();
  on.serve(new on.HackrfRadio());
  const radio = new FakeHackRf(host.clock);
  radio.board = board;
  usb = [];
  host.log = (line) => /^(in|out) /.test(line) && usb.push(line);
  host.plug(radio);
  host.posts.length = 0;
  inUse = true;
  host.send({ type: "open", vendorId: radio.vendorId, productId: radio.productId, serial: "fake" });
  return { radio, opened: await host.post("opened") };
}

const AUTO: HackrfGains = { lna: 32, vga: 20, amp: false, auto: true };
const byHand = (lna: number, vga: number): HackrfGains => ({ lna, vga, amp: false, auto: false });
const scan = (s: Partial<ScanSettings>): ToRadio => ({ type: "scan", settings: { loMhz: 0, hiMhz: 400, binHz: 100_000, hackrf: AUTO, rtlGain: null, ...s } });

/** The values of a request to read (its index), or the data of one to write. */
const sent = (request: number) => usb.map((l) => l.split(" ")).filter(([, r]) => r === String(request)).map(([way, , , index, data]) => (way === "in" ? parseInt(index, 16) : data));
/** Where it was tuned, Hz. */
const tuned = () => sent(16).map((d) => {
  const v = new DataView(Uint8Array.from(String(d).match(/../g)!, (x) => parseInt(x, 16)).buffer);
  return v.getUint32(0, true) * 1e6 + v.getUint32(4, true);
});

/** The `n`th whole row from now. */
async function wholeRow(n = 1): Promise<Row> {
  let row!: Float32Array;
  for (let i = 0; i < n; i++) ({ row } = await host.post("row", 60_000, (m) => !m.partial));
  const { startHz, binHz } = host.posts.findLast((m) => m.type === "grid")!.grid;
  return { row, startHz, binHz };
}

/** Mean power of a stretch, dB. */
function level(values: Float32Array): number {
  return 10 * Math.log10(values.reduce((sum, v) => sum + 10 ** (v / 10), 0) / values.length);
}
const between = ({ row, startHz, binHz }: Row, lo: number, hi: number) => level(row.subarray(Math.ceil((lo - startHz) / binHz), Math.floor((hi - startHz) / binHz)));

/** The level around `hz` in the sweep, and in what the map is given while something else goes on there. */
async function bothLevels(hz: number, meanwhile: ToRadio): Promise<{ sweep: number; live: number }> {
  const seen: Row[] = [];
  for (let i = 0; i < 8; i++) seen.push(await wholeRow());
  const sweep = level(Float32Array.from(seen, (r) => between(r, hz - 5e6, hz + 5e6)));
  host.send(meanwhile);
  await host.post("live"); // the first are from the search for the gain
  await host.clock.run(1500);
  const live = level(host.posts.findLast((m) => m.type === "live")!.values);
  return { sweep, live };
}
const listen = (freqHz: number): ToRadio => ({ type: "listen", freqHz, settings: { mode: "am", bandwidthHz: 10e3, squelch: "off", squelchDb: -60 }, deemphasisUs: 50 });

test("each board by its name, and where it receives", { skip }, async () => {
  const opened: Record<number, Extract<FromRadio, { type: "opened" }>> = {};
  for (const board of [ONE, R9, PRO, 9]) opened[board] = (await plug(board)).opened;
  const older = { type: "opened", detail: "made up 1.0", minHz: 1e6, maxHz: 6000e6 };
  assert.deepEqual(opened, {
    [ONE]: { ...older, name: "HackRF One" },
    [R9]: { ...older, name: "HackRF One r9" },
    [PRO]: { ...older, name: "HackRF Pro", minHz: 100e3, lna: [0, 17, 33] },
    9: { ...older, name: "board 9" },
  });
});

test("the whole band begins at 0 on a Pro, at 1 MHz on the others", { skip }, async () => {
  const swept: [number, number, string][] = [];
  for (const board of [ONE, R9, PRO]) {
    await plug(board);
    host.send(scan({ hiMhz: 6000 }));
    const { grid } = await host.post("grid");
    await wholeRow();
    swept.push([grid.startHz, grid.startHz + grid.bins * grid.binHz, String(sent(26)[0]).slice(18)]);
  }
  // the ranges as they go to the radio: MHz, 16 bits, the lowest byte first
  const older = [1e6, 6001e6, "01007117"];
  assert.deepEqual(swept, [older, older, [0, 6000e6, "00007017"]]);
});

for (const binHz of [25_000, 100_000]) {
  test(`what is under 0.1 MHz makes no signals, long wave does, in bins of ${binHz / 1e3} kHz`, { skip }, async () => {
    for (const leak of [0, 1, 10, 60]) {
      const { radio } = await plug(PRO);
      radio.loudness = () => 1.6;
      // the radio's own line at 0 Hz, a time signal, a station on long wave and one on medium wave
      radio.lines = [{ hz: 0, rms: leak }, { hz: 60e3, rms: 0.5 }, { hz: 225e3, rms: 0.5 }, { hz: 1.44e6, rms: 0.5 }];
      host.send(scan({ binHz }));
      const { grid } = await host.post("grid");
      const detector = new on.dsp.Detector(grid.bins, grid.startHz, grid.binHz, 120);
      for (let i = 0; i < 40; i++) {
        const { row } = await wholeRow();
        assert.ok(row.subarray(0, Math.round(100e3 / grid.binHz)).every(Number.isNaN));
        assert.ok(row.subarray(16).every(Number.isFinite));
        detector.push(row);
      }
      const signals = detector.analyze().signals() as DetectedSignal[];
      detector.free();
      const at = signals.filter((s) => s.freq < 2e6 && s.peak_db > 10).map((s) => s.freq).sort((x, y) => x - y);
      // 100 kHz is too coarse to tell long wave from a strong line two bins below
      const heard = binHz === 100_000 && leak > 1 ? [1.44e6] : [225e3, 1.44e6];
      assert.ok(at.length === heard.length && heard.every((hz, i) => Math.abs(at[i] - hz) < binHz), `${leak} at 0 Hz: ${at.map((hz) => hz / 1e6)} MHz`);
    }
  });
}

test("automatic gain of the sweep: a Pro's rows line up with a One's, loud steps too", { skip }, async () => {
  const LOUD: [number, number][] = [[60, 60], [140, 200], [220, 700], [300, 4000]]; // MHz, RMS at 52 dB: each needs a lower gain
  const rows: Record<number, Row> = {};
  const asked: Record<number, number[]> = {};
  for (const board of [ONE, PRO]) {
    const { radio } = await plug(board);
    radio.loudness = (hz) => LOUD.find(([mhz]) => hz >= mhz * 1e6 && hz < (mhz + 20) * 1e6)?.[1] ?? 1.6;
    host.send(scan({ loMhz: 20 }));
    rows[board] = await wholeRow(30);
    asked[board] = [...new Set(sent(19) as number[])].sort((a, b) => a - b);
  }
  assert.deepEqual(asked[PRO], [0, 16, 32]);
  assert.ok(asked[ONE].some((lna) => lna % 16), "a One has more");
  for (let mhz = 20; mhz < 400; mhz += 20) {
    const [one, pro] = [ONE, PRO].map((b) => between(rows[b], mhz * 1e6, (mhz + 20) * 1e6));
    assert.ok(Math.abs(pro - one) < 0.8, `${mhz} MHz: ${pro.toFixed(1)} dB, a One ${one.toFixed(1)}`);
  }
});

test("captures and listening: at gains a Pro has, on the scale of its sweep", { skip }, async () => {
  const apart: Record<string, number> = {};
  for (const hackrf of [AUTO, byHand(24, 16), byHand(33, 20)]) {
    for (const board of [ONE, PRO]) {
      const { radio } = await plug(board);
      radio.loudness = () => 14; // over the converter's rounding at all of them
      host.send(scan({ hackrf }));
      const { sweep, live } = await bothLevels(150e6, listen(150e6));
      apart[`${hackrf.auto ? "auto" : hackrf.lna} ${board}`] = live - sweep;
      if (board === PRO) assert.ok(sent(19).every((lna) => [0, 16, 32].includes(lna as number)), `${sent(19)}`);
      host.send({ type: "stopListen" });
      host.send({ type: "capture", id: 1, centerHz: 150e6, sampleRate: 2_280_000, seconds: 0.2 });
      const { rms, vga } = await host.post("capture");
      assert.ok(rms > 12 && rms < 30, `RMS ${rms}`);
      assert.equal(vga, sent(20).at(-1), "the capture says what the radio was set to");
    }
  }
  // how far apart the two are has nothing to do with the gain, nor with the board
  for (const [what, dB] of Object.entries(apart)) assert.ok(Math.abs(dB - apart[`auto ${ONE}`]) < 0.5, `${what}: ${dB.toFixed(2)} dB, not ${apart[`auto ${ONE}`].toFixed(2)}`);
});

test("gains set by hand: the nearest a Pro has", { skip }, async () => {
  await plug(PRO);
  const got: unknown[] = [];
  for (const lna of [0, 8, 16, 17, 24, 32, 33, 40]) {
    host.send(scan({ hackrf: byHand(lna, 16) }));
    await wholeRow();
    got.push([lna, sent(19).at(-1), sent(20).at(-1)]);
  }
  assert.deepEqual(got, [[0, 0, 16], [8, 0, 16], [16, 16, 16], [17, 16, 16], [24, 16, 16], [32, 32, 16], [33, 32, 16], [40, 32, 16]]);
  // what was set for a Pro, once a One gets it too
  await plug(ONE);
  for (const lna of [17, 33]) {
    host.send(scan({ hackrf: byHand(lna, 16) }));
    await wholeRow();
  }
  assert.deepEqual(sent(19), [16, 32]);
});

test("long wave is tuned to from above, as nothing tunes below 0 Hz", { skip }, async () => {
  await plug(PRO);
  host.send(listen(198e3));
  await host.post("listening");
  assert.deepEqual([...new Set(tuned())], [498e3]);
  await plug(ONE);
  host.send(listen(1e6));
  await host.post("listening");
  assert.deepEqual([...new Set(tuned())], [700e3], "a One as ever");
});

test("another sample rate on the same frequency: a decoder after listening there", { skip }, async () => {
  const { onAir } = await import("./testing/hackrf-on-air.ts");
  for (const board of [ONE, PRO]) {
    const { radio } = await plug(board);
    radio.onAir = onAir(on.dsp);
    host.send(listen(144.8e6)); // at 2.28 MS/s
    await host.post("listening");
    await host.clock.run(500);
    host.send({ type: "aprs", freqHz: 144.8e6, around: null }); // at 2 MS/s
    await host.post("aprs", 10_000, (m) => m.packets > 0);
  }
});

test("a Pro is sent no request that a One is not", { skip }, async () => {
  const requests: Record<number, string[]> = {};
  for (const board of [ONE, PRO]) {
    const { radio } = await plug(board);
    radio.loudness = (hz) => (hz >= 60e6 && hz < 80e6 ? 200 : 1.6);
    host.send(scan({}));
    await wholeRow(12);
    host.send(scan({ hackrf: { ...byHand(16, 20), amp: true } }));
    await wholeRow();
    for (const m of [{ sampleRate: 2_280_000 }, { sampleRate: 20e6 }, { sampleRate: 125_000, narrow: true }]) {
      host.send({ type: "capture", id: 1, centerHz: 162e6, seconds: 0.1, ...m });
      await host.post("capture");
    }
    host.send(listen(120e6));
    await host.post("listening");
    host.send({ type: "sense", freqHz: 868.3e6 });
    await host.post("sensing", 5000, (m) => m.freqHz !== null);
    host.send({ type: "stop" });
    await host.post("stopped");
    await unplug();
    requests[board] = [...new Set(usb.map((l) => l.split(" ").slice(0, 2).join(" ")))].sort();
  }
  assert.deepEqual(requests[PRO], requests[ONE]);
});

test("told its clock error, a HackRF's rows move onto the true scale without starting over, and captures tune beside", { skip }, async () => {
  const { radio } = await plug(ONE);
  // this one is exact; one 100 ppm fast would see the line 100 ppm lower, so the line is 100 ppm higher than it says
  radio.lines = [{ hz: 2412.3e6, rms: 5 }];
  host.send(scan({ loMhz: 2400, hiMhz: 2440, hackrf: byHand(24, 16) }));
  const peak = ({ row, startHz, binHz }: Row) => startHz + (row.indexOf(Math.max(...row.filter(Number.isFinite))) + 0.5) * binHz;
  const before = peak(await wholeRow(2));
  assert.ok(Math.abs(before - 2412.3e6) < 100e3, String(before));
  const grids = host.posts.filter((m) => m.type === "grid").length;
  const requests = usb.length;
  host.send({ type: "clock", ppm: 100 });
  const after = peak(await wholeRow(2));
  assert.ok(Math.abs(after - 2412.3e6 * (1 + 100e-6)) < 100e3, `${before} → ${after}`);
  assert.equal(host.posts.filter((m) => m.type === "grid").length, grids, "the same grid: the detector's history goes on");
  assert.deepEqual(usb.slice(requests), [], "nothing sent to the radio in the middle of its sweep");
  host.send({ type: "capture", id: 1, centerHz: 150e6, sampleRate: 2_280_000, seconds: 0.1 });
  const c = await host.post("capture");
  assert.deepEqual([c.centerHz, c.ppm], [150e6, 100]);
  assert.ok(Math.abs(tuned().at(-1)! - 150e6 / (1 + 100e-6)) < 1, String(tuned().at(-1)));
});
