// node --experimental-strip-types --test src/recording-worker.test.ts
// Made-up recordings played by the worker that stands in for a radio (radio/recording-radio.ts): what it shows, what
// recognition gets of them, and what the decoders hear. Skipped until the WASM module is built.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { afterEach, before, test } from "node:test";

import type { FromRadio, Identified, ScanSettings, ToRadio } from "./radio/protocol.ts";
import type { Recording } from "./recordings.ts";
import { hamsStops } from "./hams.ts";
import { faxStops } from "./fax.ts";
import { DSC_HZ } from "./dsc.ts";
import { navtexStops } from "./navtex.ts";
import { regionById } from "./region.ts";
import { safetynetStops } from "./safetynet.ts";
import { aeroStops } from "./aero.ts";
import { SARSAT_HZ } from "./sarsat.ts";
import { TRAILS_ROWS } from "./trails.ts";
import { GALILEO_HZ } from "./galileo.ts";
import { timecodeTuning } from "./timecode.ts";
import { noWasm, WorkerHost } from "./testing/worker-host.ts";

type Row = Extract<FromRadio, { type: "row" }>;
type Capture = Extract<FromRadio, { type: "capture" }>;

const skip = noWasm;
let host: WorkerHost;
let dsp: typeof import("./dsp/pkg/sdretriever_dsp.js");
let serve: () => void;

before(async () => {
  if (skip) return;
  host = new WorkerHost();
  await host.start(async () => {
    dsp = await import("./dsp/pkg/sdretriever_dsp.js");
    serve = (await import("./radio/recording-radio.ts")).serve;
    serve();
  });
});

let playing = false;
afterEach(async () => {
  if (!playing) return;
  playing = false;
  host.send({ type: "close" });
  await host.post("closed");
});

/** A file whose bytes come at once: the test's clock doesn't wait for a real one. */
const blob = (b: Uint8Array): Blob =>
  ({ size: b.length, slice: (from: number, to: number) => ({ arrayBuffer: async () => b.slice(from, to).buffer }) }) as unknown as Blob;

/** The recording `of`, opened. */
async function play(of: Omit<Recording, "name" | "samples"> & { samples: Uint8Array | Blob }) {
  serve();
  host.posts.length = 0;
  playing = true;
  const samples = of.samples instanceof Uint8Array ? blob(of.samples) : of.samples;
  host.send({ type: "open", vendorId: 0, productId: 0, serial: "", recording: { ...of, name: "made up", samples } });
  return host.post("opened");
}

const SCAN: ToRadio = {
  type: "scan",
  // far from the recordings: they are swept whole, whatever a radio would be asked for
  settings: { loMhz: 1000, hiMhz: 1100, binHz: 100_000, hackrf: { lna: 24, vga: 16, amp: false, auto: true }, rtlGain: null } satisfies ScanSettings,
};

let id = 0;
async function captured(centerHz: number, sampleRate: number, seconds: number, more: { narrow?: boolean; pulses?: boolean } = {}): Promise<Capture> {
  host.send({ type: "capture", id: ++id, centerHz, sampleRate, seconds, ...more });
  return host.post("capture", 1000, (m) => m.id === id);
}

function identify(c: Capture, hz: number, widthHz: number): Identified {
  const i = new dsp.Identifier();
  const [r] = i.identify(new Uint8Array(c.cs8), c.sampleRate, c.centerHz, Float64Array.of(hz - c.centerHz), Float64Array.of(widthHz), ["x"]) as Identified[];
  i.free();
  return r;
}

/** Interleaved int8 as another format, `gain` times as loud. */
function as(format: "cu8" | "ci16_be" | "cf32_le", cs8: Uint8Array, gain = 1): Uint8Array {
  if (format === "cu8") return cs8.map((b) => b ^ 0x80);
  const x = new Int8Array(cs8.buffer, cs8.byteOffset, cs8.length);
  if (format === "cf32_le") return new Uint8Array(Float32Array.from(x, (v) => (v / 128) * gain).buffer);
  const out = new DataView(new ArrayBuffer(2 * x.length));
  x.forEach((v, i) => out.setInt16(2 * i, Math.round(v * 256 * gain)));
  return new Uint8Array(out.buffer);
}

const rms = (b: ArrayBuffer) => Math.sqrt(new Int8Array(b).reduce((n, v) => n + v * v, 0) / b.byteLength);

/** Two seconds of broadcast FM on 100 and 100.6 MHz, recorded at 99.9 MHz. */
const FM = { centerHz: 99.9e6, sampleRate: 2_280_000 };
const fm = () => dsp.synth_fm(FM.sampleRate, 2, Float64Array.of(100e3, 700e3), Uint32Array.of(0, 1), 1);

/** Where a row is highest, Hz, and how far over its middle. */
function peak(row: Row, grid: { startHz: number; binHz: number }) {
  const finite = [...row.row].filter(Number.isFinite).sort((a, b) => a - b);
  const top = finite[finite.length - 1];
  return { hz: grid.startHz + (row.row.indexOf(top) + 0.5) * grid.binHz, db: top - finite[finite.length >> 1] };
}

test("a recording shows its whole band, twenty rows a second", { skip }, async () => {
  const opened = await play({ ...FM, format: "ci8", samples: fm() });
  assert.deepEqual([opened.name, opened.minHz, opened.maxHz], ["made up", 98.76e6, 101.04e6]);
  host.send(SCAN);
  const { grid } = await host.post("grid");
  const from = host.clock.now;
  const row = await host.post("row", 60_000, (m) => m.sweep === 41);
  assert.ok(Math.abs(host.clock.now - from - 2000) < 60, `40 rows took ${host.clock.now - from} ms`);
  assert.equal(row.row.length, grid.bins);
  // the ends stay empty, or the detector would take the first and the last bin for all the noise around
  assert.ok(Number.isNaN(row.row[0]) && Number.isNaN(row.row[grid.bins - 1]));
  assert.ok(row.row.filter(Number.isFinite).length >= 0.79 * (FM.sampleRate / grid.binHz));
  const { hz, db } = peak(row, grid);
  assert.ok(db > 10 && Math.min(Math.abs(hz - 100e6), Math.abs(hz - 100.6e6)) < 100e3, `${hz} Hz, ${db} dB`);
});

test("the receiver's own spike in the middle is not shown, a signal there is", { skip }, async () => {
  const fs = 250_000;
  const keyed = new Uint8Array(2 * fs);
  let phase = 0;
  let seed = 1;
  const noise = () => ((seed = (Math.imul(seed, 1_103_515_245) + 12_345) >>> 0) >>> 16) % 5 - 2;
  for (let k = 0; k < fs; k++) {
    phase += (2 * Math.PI * (Math.floor(k / 50) % 2 ? 6e3 : -6e3)) / fs; // FSK around the centre, on for a tenth of the time
    const on = Math.floor(k / 5000) % 10 === 0 ? 20 : 0;
    keyed[2 * k] = 9 + Math.round(on * Math.cos(phase)) + noise();
    keyed[2 * k + 1] = 5 + Math.round(on * Math.sin(phase)) + noise();
  }
  await play({ centerHz: 433.92e6, sampleRate: fs, format: "ci8", samples: keyed });
  host.send(SCAN);
  const { grid } = await host.post("grid");
  host.posts.length = 0;
  await host.clock.run(1000);
  const heights = host.posts.filter((m): m is Row => m.type === "row").map((m) => peak(m, grid));
  const loud = heights.filter((p) => p.db > 12);
  assert.ok(loud.length >= 2 && loud.length < heights.length / 2, `${loud.length} of ${heights.length} rows`);
  assert.ok(loud.every((p) => Math.abs(p.hz - 433.92e6) < 15e3), loud.map((p) => p.hz).join());
});

test("recognition gets what was recorded, to the bit, where it would take more than there is", { skip }, async () => {
  const cs8 = fm();
  for (const [format, samples] of [["ci8", cs8], ["cu8", as("cu8", cs8)]] as const) {
    await play({ ...FM, format, samples });
    const c = await captured(100.3e6, 4_560_000, 3);
    assert.deepEqual([c.sampleRate, c.centerHz], [FM.sampleRate, FM.centerHz]);
    assert.deepEqual(new Uint8Array(c.cs8), cs8);
    const wide = await captured(100.3e6, 20_000_000, 0.08);
    assert.deepEqual([wide.sampleRate, wide.cs8.byteLength], [FM.sampleRate, 2 * 182_400]);
    assert.equal(identify(c, 100.6e6, 250e3).classification.class, "fm_broadcast");
    host.send({ type: "close" });
    await host.post("closed");
  }
});

test("a quiet recording of finer samples comes at the level of a radio", { skip }, async () => {
  const cs8 = fm();
  for (const [format, gain] of [["ci16_be", 0.02], ["cf32_le", 0.001], ["cf32_le", 300]] as const) {
    await play({ ...FM, format, samples: as(format, cs8, gain) });
    const c = await captured(100e6, 4_560_000, 1);
    assert.ok(Math.abs(rms(c.cs8) - 20) < 2, `${format} times ${gain}: ${rms(c.cs8)}`);
    assert.equal(identify(c, 100e6, 250e3).classification.class, "fm_broadcast");
    host.send(SCAN);
    const row = await host.post("row");
    const loudest = Math.max(...row.row.filter(Number.isFinite));
    assert.ok(loudest > -60 && loudest < 0, `rows at ${loudest} dB`);
    host.send({ type: "close" });
    await host.post("closed");
  }
});

test("a decoder that insists on its own rate and centre gets them", { skip }, async () => {
  // DAB at 2.4 MS/s, recorded 150 kHz beside the block's centre
  const block = 220.352e6;
  const r = new dsp.Retuner(2_048_000, 2_400_000, 0);
  const floats = Float32Array.from(new Int8Array(dsp.synth_dab(0, 0, 0, 1.92, 4).buffer), (v) => v / 128);
  const up = r.push(floats);
  r.free();
  const beside = new dsp.Retuner(2_400_000, 2_400_000, -150e3);
  const samples = new Uint8Array(beside.push(up).slice().buffer);
  beside.free();
  await play({ centerHz: block - 150e3, sampleRate: 2_400_000, format: "cf32_le", samples });
  const c = await captured(block, 2_048_000, 1);
  assert.deepEqual([c.sampleRate, c.centerHz, c.cs8.byteLength], [2_048_000, block, 2 * 2_048_000]);
  const { dab } = identify(c, block, 1.5e6);
  assert.ok(dab && dab.fibs_ok > 50, `${dab?.fibs_ok} blocks of the FIC`);
});

test("a long narrow capture ends with the recording", { skip }, async () => {
  const hz = 113.1e6;
  await play({ centerHz: hz + 30e3, sampleRate: 125_000, format: "ci8", samples: dsp.synth_vor(125_000, -30e3 + 60, 12, 57, 0, "TST", 3) });
  const c = await captured(hz, 125_000, 20, { narrow: true });
  assert.deepEqual([c.sampleRate, c.centerHz], [125_000, hz]);
  assert.ok(Math.abs(c.cs8.byteLength / 2 - 12 * 125_000) < 1000, `${c.cs8.byteLength / 250_000} s`);
  assert.ok(Math.abs((identify(c, hz, 30e3).vor?.radial_deg ?? 0) - 57) < 2);
});

test("listening plays as fast as it was recorded, over and over, until a stop", { skip }, async () => {
  await play({ ...FM, format: "ci8", samples: fm() });
  host.send(SCAN);
  await host.post("row");
  host.send({ type: "listen", freqHz: 100.6e6, settings: { mode: "wfm", bandwidthHz: 200e3, squelch: "off", squelchDb: -60 }, deemphasisUs: 50 });
  await host.post("listening", 5000, (m) => m.freqHz === 100.6e6);
  host.posts.length = 0;
  await host.clock.run(7000);
  const heard = host.posts.filter((m) => m.type === "audio").reduce((s, m) => s + m.samples.length / (m.channels ?? 1) / m.rate, 0);
  assert.ok(Math.abs(heard - 7) < 0.4, `${heard} s of sound in 7`);
  assert.ok(host.posts.filter((m) => m.type === "live").length > 20, "the spectrum goes on");
  assert.equal(host.posts.filter((m) => m.type === "row").length, 0);
  host.send({ type: "stopListen" });
  await host.post("row");
});

test("a stop goes unannounced, so that it can't end the session started after it", { skip }, async () => {
  await play({ ...FM, format: "ci8", samples: fm() });
  host.send(SCAN);
  await host.post("row");
  const listen: Extract<ToRadio, { type: "listen" }> = { type: "listen", freqHz: 100.6e6, settings: { mode: "wfm", bandwidthHz: 200e3, squelch: "off", squelchDb: -60 }, deemphasisUs: 50 };
  const watch: Extract<ToRadio, { type: "watch" }> = { type: "watch", system: "dvbt2", freqHz: FM.centerHz, widthHz: 1.7e6, service: null };
  for (const [start, stop, says] of [[listen, "stopListen", "listening"], [watch, "stopWatch", "watching"]] as const) {
    host.send(start);
    await host.post(says, 5000, (m) => m.freqHz !== null);
    await host.clock.run(500);
    host.posts.length = 0;
    host.send({ type: stop });
    await host.post("row"); // it is over: the sweep goes on
    host.send(start);
    await host.post(says);
    assert.deepEqual(host.posts.filter((m) => m.type === says), [{ type: says, freqHz: start.freqHz }]);
    host.send({ type: stop });
    await host.post("row");
  }
});

test("a decoder hears a channel of a recording wider and slower than it wants", { skip }, async () => {
  for (const fs of [250_000, 8_000_000]) {
    const seconds = fs > 1e6 ? 3 : 6;
    await play({ centerHz: 144.75e6, sampleRate: fs, format: "ci8", samples: dsp.synth_aprs(fs, 50e3, 0, seconds, 10, 20, 3) });
    host.send({ type: "aprs", freqHz: 144.8e6, around: null });
    const m = await host.post("aprs", 15_000, (m) => m.packets > 0);
    assert.ok(m.stations.length > 0, `${fs} S/s`);
    host.send({ type: "close" });
    await host.post("closed");
  }
});

test("time signals in a recording narrower than the decoder's stream", { skip }, async () => {
  const opened = await play({ centerHz: 187.75e3, sampleRate: 300_000, format: "ci8", samples: dsp.synth_timecode(300_000, 1_796_252_400, 9) });
  host.send({ type: "timecode", freqHz: timecodeTuning(opened) });
  const { summary } = await host.post("timecode", 15_000, (m) => m.summary.stations.length > 2);
  assert.deepEqual(summary.stations.map((s) => s.id).sort(), ["DCF49", "HGA22", "e-CzasPL"]);
  assert.ok(summary.stations.every((s) => Math.abs(s.unix_s - 1_796_252_400) <= 9));
});

test("NAVTEX in a narrow recording", { skip }, async () => {
  const opened = await play({ centerHz: 504e3, sampleRate: 96_000, format: "ci8", samples: dsp.synth_navtex(96_000, 0, 24) });
  const [freqHz] = navtexStops(opened);
  assert.ok(freqHz >= opened.minHz && freqHz <= opened.maxHz);
  host.send({ type: "navtex", freqHz });
  const { summary } = await host.post("navtex", 30_000, (m) => m.summary.messages.some((x) => x.whole));
  const [m] = summary.messages.filter((x) => x.whole);
  assert.deepEqual([m.hz, m.id, m.text], [490e3, "LA07", "DEMO HARBOUR\nDREDGING IN THE NORTH CHANNEL.\nPASS AT LOW SPEED."]);
});

test("ships calling each other on short waves", { skip }, async () => {
  const [, , , , hz] = DSC_HZ;
  const opened = await play({ centerHz: hz, sampleRate: 48_000, format: "ci8", samples: dsp.synth_dsc_calls(48_000, hz, 0, 58) });
  assert.ok(hz >= opened.minHz && hz <= opened.maxHz);
  host.send({ type: "dsc", freqHz: hz });
  const { summary } = await host.post("dsc", 70_000, (m) => m.summary.calls.length > 4);
  assert.deepEqual(summary.calls.map((c) => [c.from, c.format, c.hz]), [
    ["002619999", 116, 8414.5e3],
    ["538999904", 120, 8414.5e3],
    ["002619999", 120, 8414.5e3],
    ["538999903", 112, 8414.5e3],
    ["002119999", 120, 8436.5e3],
  ]);
});

test("SafetyNET in a recording of the satellite's channel", { skip }, async () => {
  const opened = await play({ centerHz: 1541.45e6, sampleRate: 96_000, format: "ci8", samples: dsp.synth_safetynet(96_000, 0, 60) });
  const [freqHz, ...more] = safetynetStops(opened);
  assert.ok(freqHz >= opened.minHz && freqHz <= opened.maxHz && !more.length, String(freqHz));
  host.send({ type: "safetynet", freqHz });
  const { summary } = await host.post("safetynet", 60_000, (m) => m.summary.messages.some((x) => x.whole));
  const [m] = summary.messages.filter((x) => x.whole);
  assert.deepEqual([m.region, m.id, m.kind, m.priority, m.area], [1, 2102, "warning", 2, { shape: "circle", lat: 48, lon: -20, nm: 300 }]);
  assert.match(m.text, /^GALE WARNING\n/);
  const [on] = summary.on_air;
  assert.ok(on.hz === 1541.45e6 && Math.abs(on.off_hz - 1150) < 10 && on.db > 10, JSON.stringify(on));
});

test("a satellite's channels to aircraft in a recording", { skip }, async () => {
  const satellite = new dsp.AeroTransmitter(250_000);
  const opened = await play({ centerHz: 1545.11e6, sampleRate: 250_000, format: "ci8", samples: satellite.next(40 * 250_000) });
  satellite.free();
  const [freqHz, ...more] = aeroStops(opened);
  assert.ok(freqHz >= opened.minHz && freqHz <= opened.maxHz && !more.length, String(freqHz));
  host.send({ type: "aero", freqHz });
  const { summary } = await host.post("aero", 60_000, (m) => m.summary.aircraft.filter((a) => a.reg).length === 4 && m.summary.satellite_deg !== null);
  assert.deepEqual([summary.satellite_deg, summary.stations.map((s) => s.name).sort()], [-54, ["Burum", "Laurentides"]]);
  assert.deepEqual(summary.on_air.map((c) => [Math.round(c.hz / 1e3), c.bits_s]).sort(), [[1545045, 600], [1545060, 1200], [1545180, 10500]]);
  assert.ok(summary.messages.length > 0 && summary.messages.every((m) => m.acars.crc_ok && !m.down));
});

test("who spoke on an inland waterway, by the signature after it", { skip }, async () => {
  await play({ centerHz: 156.45e6, sampleRate: 240_000, format: "ci8", samples: dsp.synth_signed(240_000, 50e3, "9244038075") });
  host.send({ type: "listen", freqHz: 156.5e6, settings: { mode: "nfm", bandwidthHz: 12_500, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  assert.deepEqual((await host.post("signed", 20_000)).ids, ["9244038075"]);
});

test("a selective call on the channel listened to: that there was one, not for whom", { skip }, async () => {
  await play({ centerHz: 159.3e6, sampleRate: 240_000, format: "ci8", samples: dsp.synth_called(240_000, 50e3, 3, 1) });
  host.send({ type: "listen", freqHz: 159.35e6, settings: { mode: "nfm", bandwidthHz: 12_500, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  const { call } = await host.post("called", 20_000);
  assert.deepEqual([Object.keys(call).sort(), call.system, Math.round(call.tone_ms / 5) * 5], [["system", "tone_ms"], "ZVEI", 70]);
});

test("the clock of WWV, while listening to it", { skip }, async () => {
  const station = new dsp.WwvTransmitter("WWV", 48_000, 14.5e3, 1_796_212_770);
  await play({ centerHz: 10e6 - 14.5e3, sampleRate: 48_000, format: "ci8", samples: station.next(95 * 48_000) });
  station.free();
  host.send({ type: "listen", freqHz: 10e6, settings: { mode: "am", bandwidthHz: 8_000, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  const { freqHz, time } = await host.post("timeHeard", 120_000);
  assert.deepEqual([freqHz, time.id, time.unix_s, time.summer, time.dut1_ms], [10e6, "WWV", 1_796_212_860, false, 300]);
});

test("teletype, while listening to it", { skip }, async () => {
  const station = new dsp.RttyTransmitter("SAMPLE FORECAST: WEST 5 TO 6\nNNNN\n", 50, 450, 48_000, 11e3);
  await play({ centerHz: 7.635e6, sampleRate: 48_000, format: "ci8", samples: station.next(14 * 48_000) });
  station.free();
  host.send({ type: "listen", freqHz: 7644.5e3, settings: { mode: "usb", bandwidthHz: 2_700, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  for (;;) {
    const { freqHz, texts } = await host.post("written", 60_000);
    const [{ stationHz, text }] = texts;
    if (text.open) continue;
    assert.deepEqual([freqHz, Math.round(stationHz / 100) * 100, text.shift_hz, text.baud], [7644.5e3, 7646e3, 450, 50]);
    assert.match(text.text, /FORECAST: WEST 5 TO 6\nNNNN$/);
    break;
  }
});

test("Morse, while listening to it", { skip }, async () => {
  const station = new dsp.MorseTransmitter("CQ CQ DE Q0TEST Q0TEST K\n", 22, 48_000, 11e3);
  await play({ centerHz: 14.01e6, sampleRate: 48_000, format: "ci8", samples: station.next(25 * 48_000) });
  station.free();
  host.send({ type: "listen", freqHz: 14_020.9e3, settings: { mode: "cw", bandwidthHz: 500, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  for (;;) {
    const { texts } = await host.post("written", 60_000);
    const { stationHz, text } = texts[0];
    if (!text.text.includes("DE Q0TEST Q0TEST K")) continue;
    assert.deepEqual([texts.length, text.kind, Math.round(stationHz / 10) * 10, Math.round(1.2 * text.baud)], [1, "morse", 14_021e3, 22]);
    break;
  }
});

test("ALE, who calls whom", { skip }, async () => {
  const stations = new dsp.AleTransmitter(["Q0TEST>Q1TEST", "Q1TEST>Q0TEST:SEE YOU ON 14 MHZ"], 2, 48_000, 11e3);
  await play({ centerHz: 14.098e6, sampleRate: 48_000, format: "ci8", samples: stations.next(25 * 48_000) });
  stations.free();
  host.send({ type: "listen", freqHz: 14_109e3, settings: { mode: "usb", bandwidthHz: 2_700, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  for (;;) {
    const { texts } = await host.post("written", 60_000);
    // the listening begins somewhere in a call, and what is meant for one station stays between the two
    const lines = texts[0].text.text.split("\n");
    if (!lines.includes("TO Q1TEST, THIS IS Q0TEST") || !lines.includes("TO Q0TEST, MESSAGE, THIS IS Q1TEST")) continue;
    assert.deepEqual([texts.length, texts[0].text.kind, Math.round(texts[0].stationHz / 100) * 100], [1, "ale", 14_109e3]);
    assert.ok(!texts[0].text.text.includes("SEE YOU"));
    break;
  }
});

test("PSK31, everybody in the sideband at once", { skip }, async () => {
  const texts = ["CQ CQ CQ de Q0TEST Q0TEST pse k\r\n", "Hello Max, my name is Eva. Q1TEST k\r\n"];
  const stations = new dsp.PskTransmitter(texts, 31.25, 48_000, Float64Array.from([11_000, 11_900]));
  await play({ centerHz: 14.06e6, sampleRate: 48_000, format: "ci8", samples: stations.next(25 * 48_000) });
  stations.free();
  host.send({ type: "listen", freqHz: 14_070e3, settings: { mode: "usb", bandwidthHz: 2_700, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  for (;;) {
    const read = (await host.post("written", 60_000)).texts.sort((a, b) => a.stationHz - b.stationHz);
    if (read.length < 2 || !read[0].text.text.includes("pse k") || !read[1].text.text.includes("Q1TEST k")) continue;
    assert.deepEqual(read.map((t) => [t.text.kind, t.text.baud, Math.round(t.stationHz / 10) * 10]), [["psk", 31.25, 14_071e3], ["psk", 31.25, 14_071.9e3]]);
    assert.deepEqual([read[0].text.text.startsWith("CQ CQ CQ de Q0TEST"), read[1].text.text.startsWith("Hello Max, my name")], [true, true]);
    break;
  }
});

test("a text and a picture in the sound of a broadcast", { skip }, async () => {
  const station = new dsp.RadiogramTransmitter(["This is a sample of radio to read.\nNow a picture:", "Thank you."], 48_000, 11e3);
  await play({ centerHz: 7.769e6, sampleRate: 48_000, format: "ci8", samples: station.next(55 * 48_000) });
  station.free();
  host.send({ type: "listen", freqHz: 7780e3, settings: { mode: "am", bandwidthHz: 8_000, squelch: "off", squelchDb: -50 }, deemphasisUs: 50 });
  for (;;) {
    const [{ stationHz, about, picture }] = (await host.post("drawn", 120_000)).pictures;
    assert.deepEqual([stationHz, about.mode, picture.width, picture.height], [7780e3, "MFSK32", 120, about.rows]);
    if (about.open) continue;
    assert.deepEqual([about.rows, picture.rgba.length], [90, 4 * 120 * 90]);
    break;
  }
  for (;;) {
    const { texts } = await host.post("written", 60_000);
    if (!texts[0].text.text.includes("Thank you.")) continue;
    assert.deepEqual([texts.length, texts[0].text.kind, texts[0].text.baud, texts[0].stationHz], [1, "mfsk", 31.25, 7780e3]);
    assert.match(texts[0].text.text, /^This is a sample of radio to read\.\nNow a picture:\nPic:120x90C;/);
    break;
  }
});

test("a weather chart in a narrow recording", { skip }, async () => {
  const station = new dsp.FaxTransmitter(48_000);
  const opened = await play({ centerHz: 7.88e6, sampleRate: 48_000, format: "ci8", samples: station.next(40) });
  station.free();
  const [freqHz] = faxStops(opened);
  assert.ok(freqHz >= opened.minHz && freqHz <= opened.maxHz);
  host.send({ type: "fax", freqHz });
  const { summary, images } = await host.post("fax", 60_000, (m) => m.images.some((i) => i.height > 40));
  assert.deepEqual(summary.on_air, [7.88e6]);
  const [p] = summary.pictures;
  assert.deepEqual([p.hz, p.width, p.lines_a_minute, images.at(-1)!.width], [7.88e6, 1810, 120, 1810]);
  // paper and ink
  const { grey } = images.at(-1)!;
  assert.ok(grey.some((v) => v < 40) && grey.filter((v) => v > 200).length > 0.7 * grey.length);
});

test("distress beacons in a recording that holds their band", { skip }, async () => {
  const opened = await play({ centerHz: 406.07e6, sampleRate: 240_000, format: "ci8", samples: dsp.synth_sarsat(240_000, 406.07e6, 0, 5, 48.5, -30.25) });
  assert.ok(SARSAT_HZ >= opened.minHz && SARSAT_HZ <= opened.maxHz);
  host.send({ type: "sarsat", freqHz: SARSAT_HZ });
  const { summary } = await host.post("sarsat", 15_000, (m) => m.summary.bursts > 0);
  const [b] = summary.beacons;
  assert.deepEqual([b.kind, b.mmsi, b.test, b.lat!.toFixed(3), b.lon!.toFixed(3), Math.round(b.hz / 100)], ["epirb", "261123456", false, "48.500", "-30.250", 4_060_372]);
});

test("meteors in a recording that holds the radar's frequency", { skip }, async () => {
  const GRAVES_HZ = regionById("europe").echoes!.hz;
  await play({ centerHz: GRAVES_HZ + 40e3, sampleRate: 240_000, format: "ci8", samples: dsp.synth_trails(240_000, GRAVES_HZ + 40e3, GRAVES_HZ, 0, 30) });
  host.send({ type: "trails", freqHz: GRAVES_HZ });
  const { news, strip } = await host.post("trails", 60_000, (m) => m.news.echoes.length > 0);
  const [e] = news.echoes;
  assert.ok(Math.abs(e.hz - GRAVES_HZ) < 50 && e.db > 13 && e.for_s < 10, JSON.stringify(e));
  assert.equal(strip.length % TRAILS_ROWS, 0);
});

test("a geostationary weather satellite in a recording as wide as its signal", { skip }, async () => {
  const goes = new dsp.GeosatTransmitter(2_000_000, 0, 3);
  await play({ centerHz: 1694.1e6, sampleRate: 2_000_000, format: "ci8", samples: goes.next(8) });
  goes.free();
  host.send({ type: "geosat", freqHz: 1694.1e6 });
  // each second what came, with the pictures that grew, and each once more when it is over
  const seen = new Map<number, number>();
  const { summary, images } = await host.post("geosat", 60_000, (m) => {
    for (const i of m.images) seen.set(i.id, Math.max(i.height, seen.get(i.id) ?? 0));
    return m.summary.pictures.some((p) => p.whole);
  });
  assert.deepEqual([summary.mode, summary.satellite, summary.broken], ["goes_hrit", "GOES-19", 0]);
  const whole = summary.pictures.find((p) => p.whole)!;
  const image = images.find((i) => i.id === whole.id)!;
  assert.deepEqual([image.width, image.height, image.grey.length, whole.open], [whole.width, whole.height, whole.width * whole.height, false]);
  assert.ok(seen.size > 1 && summary.products.length > 1 && summary.texts.length > 0, JSON.stringify(summary.products));
  host.send({ type: "stopGeosat" });
});

test("Galileo's satellites in a recording at a rate of its own", { skip }, async () => {
  const sky = new dsp.GalileoDemo(2_400_000, Date.UTC(2026, 0, 5) / 1000);
  const opened = await play({ centerHz: GALILEO_HZ, sampleRate: 2_400_000, format: "ci8", samples: sky.next(20 * 2_400_000) });
  sky.free();
  assert.ok(GALILEO_HZ >= opened.minHz && GALILEO_HZ <= opened.maxHz);
  host.send({ type: "galileo", clock: false });
  const { report } = await host.post("galileo", 90_000, (m) => m.report.satellites.some((s) => s.pages > 1));
  // read, but the made-up operator's keys are nobody's here
  assert.deepEqual([report.verdict, report.signed, report.ahead_s], ["unknown", false, null], JSON.stringify(report));
  assert.ok(report.satellites.every((s) => [7, 11, 19, 30].includes(s.prn) && !s.confirmed && !s.refuted), JSON.stringify(report));
  host.send({ type: "stopGalileo" });
});

test("radio amateurs in a narrow recording", { skip }, async () => {
  const opened = await play({ centerHz: 14.085e6, sampleRate: 48_000, format: "ci8", samples: dsp.synth_hams(48_000, 0, 15) });
  const [freqHz] = hamsStops(opened);
  assert.ok(freqHz >= opened.minHz && freqHz <= opened.maxHz);
  host.send({ type: "hams", freqHz });
  const { summary } = await host.post("hams", 60_000, (m) => new Set(m.summary.stations.map((s) => s.mode)).size > 1);
  assert.ok(summary.stations.every((s) => s.dial_hz === { ft8: 14_074e3, ft4: 14_080e3, js8: 14_078e3, wspr: 0 }[s.mode]), JSON.stringify(summary));
});

test("once its clock is known, its frequencies are on the true scale", { skip }, async () => {
  await play({ ...FM, format: "ci8", samples: fm() });
  host.send({ type: "clock", ppm: 20 });
  const c = await captured(100e6, 4_560_000, 0.1);
  assert.ok(Math.abs(c.centerHz - FM.centerHz * (1 + 20e-6)) < 0.1, `${c.centerHz}`);
  assert.equal(c.ppm, 20);
});

test("a file that can't be read any more is an error, not silence", { skip }, async () => {
  let gone = false;
  const bytes = fm();
  const samples = { size: bytes.length, slice: (a: number, b: number) => ({ arrayBuffer: async () => (gone ? Promise.reject(new Error("could not be read")) : bytes.slice(a, b).buffer) }) } as unknown as Blob;
  await play({ ...FM, format: "ci8", samples });
  host.send(SCAN);
  await host.post("row");
  gone = true;
  assert.match((await host.post("error")).message, /could not be read/);
  host.send({ type: "capture", id: ++id, centerHz: 100e6, sampleRate: 4_560_000, seconds: 1 });
  assert.match((await host.post("captureFailed")).message, /could not be read/);
});

test("a DRM station plays from a recording: its services, its text, its audio frames", { skip }, async () => {
  const [centerHz, sampleRate, hz] = [13.7e6, 912_000, 13.81e6];
  const clip = readFileSync(new URL("../public/demo/drm-aac.bin", import.meta.url));
  const tx = new dsp.DrmDemo(sampleRate, hz - centerHz, clip, "Made-up words", 3);
  await play({ centerHz, sampleRate, format: "ci8", samples: tx.next(12 * sampleRate) });
  tx.free();
  const tune = (drmId?: number) => host.send({ type: "listen", freqHz: hz, settings: { mode: "drm", bandwidthHz: 10e3, squelch: "off", squelchDb: -50, drmId }, deemphasisUs: 50 });
  tune();
  const first = await host.post("drmStatus", 20_000, (m) => m.status.services.length === 2 && m.status.services.every((s) => s.label !== null));
  // which service plays is for the page to say
  assert.equal(first.status.decoding, false);
  const world = first.status.services.find((s) => s.audio)!;
  tune(world.id);
  const { status } = await host.post("drmStatus", 20_000, (m) => m.status.audio.ok >= 40 && m.status.text !== null);
  assert.deepEqual([status.service, status.codec?.kind, status.codec?.sample_rate, status.text], [world.id, "aac", 24_000, "Made-up words"]);
  // what was sent before the service was picked is not counted
  assert.ok(status.audio.lost <= 10, JSON.stringify(status.audio));
});
