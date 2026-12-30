// node --experimental-strip-types --test src/airspy-worker.test.ts
// Airspy R2, Mini and HF+ and HydraSDR RFOne in the shared worker (radio/software-radio.ts), through their real drivers,
// against made-up devices that sample a made-up band at the rates their firmware lists: what comes out has to be what the
// app's decoders read. Skipped until the WASM module is built.
import assert from "node:assert/strict";
import { afterEach, before, test } from "node:test";

import { clockReading } from "./clock.ts";
import { hamsStops } from "./hams.ts";
import { sstvStops } from "./sstv.ts";
import { hfdlStops } from "./hfdl.ts";
import { DSC_HZ } from "./dsc.ts";
import { navtexStops } from "./navtex.ts";
import { timecodeTuning } from "./timecode.ts";
import type { FromIsm, ToIsm } from "./radio/ism.worker.ts";
import type { FromRadio, Identified, ListenSettings, NavtexSummary, ScanSettings, SstvSummary, ToRadio } from "./radio/protocol.ts";
import { AIRSPYHF } from "./radio/airspyhf.ts";
import { kindOf } from "./radio/radios.ts";
import type { FakeAirspy, FakeAirspyHf } from "./testing/fake-airspy.ts";
import { noRtl433, noWasm, WorkerHost } from "./testing/worker-host.ts";

type Capture = Extract<FromRadio, { type: "capture" }>;

const skip = noWasm;
const load = async () => ({
  dsp: await import("./dsp/pkg/sdretriever_dsp.js"),
  fake: await import("./testing/fake-airspy.ts"),
  serve: (await import("./radio/software-radio.ts")).serve,
  stepPlan: (await import("./radio/software-radio.ts")).stepPlan,
  airspy: (await import("./radio/airspy-tuner.ts")).AIRSPY_RADIO,
  hydra: (await import("./radio/airspy-tuner.ts")).HYDRASDR_RADIO,
  hf: (await import("./radio/airspyhf-tuner.ts")).AIRSPYHF_RADIO,
});
let host: WorkerHost;
let on: Awaited<ReturnType<typeof load>>;

before(async () => {
  if (skip) return;
  host = new WorkerHost();
  await host.start(async () => {
    on = await load();
    on.serve(on.airspy); // starts the WASM module
  });
});

/** A test that failed half-way leaves its radio at work: the next one must not find it there. */
let inUse = false;
afterEach(async () => {
  if (!inUse) return;
  inUse = false;
  host.helper = () => {};
  host.send({ type: "close" });
  await host.post("closed");
});

const scan = (s: Partial<ScanSettings>): ToRadio => ({
  type: "scan",
  settings: { loMhz: 88, hiMhz: 108, binHz: 100_000, hackrf: { lna: 24, vga: 16, amp: false, auto: true }, rtlGain: null, ...s },
});
const listening = (s: Partial<ListenSettings>): ListenSettings => ({ mode: "wfm", bandwidthHz: 200e3, squelch: "off", squelchDb: -60, ...s });
let id = 0;
const capture = (centerHz: number, sampleRate: number, seconds: number, more: { narrow?: boolean; pulses?: boolean } = {}): ToRadio => ({
  type: "capture",
  id: ++id,
  centerHz,
  sampleRate,
  seconds,
  ...more,
});

/** A radio in its worker, opened. */
async function plug<T extends FakeAirspy | FakeAirspyHf>(radio: T): Promise<{ radio: T; opened: Extract<FromRadio, { type: "opened" }> }> {
  const kind = kindOf(radio);
  on.serve(kind === "hydrasdr" ? on.hydra : kind === "airspy" ? on.airspy : on.hf);
  host.plug(radio);
  host.posts.length = 0;
  inUse = true;
  host.send({ type: "open", vendorId: radio.vendorId, productId: radio.productId, serial: "fake" });
  return { radio, opened: await host.post("opened") };
}

/** What the tests put on the air, made by the app's own synthesizers. */
const SIGNALS = {
  fm: (hz: number) => on.fake.aired(hz, 2_280_000, on.dsp.synth_fm(2_280_000, 1, Float64Array.of(0, 300e3), Uint32Array.of(0, 1), 1), 0.4),
  gsm: (hz: number) => on.fake.aired(hz, 13e6 / 6, on.dsp.synth_gsm(13e6 / 6, 0, 1, false, 2), 0.05),
  // 60 Hz off, as no transmitter is exactly where the radio's clock says: the identifier takes out a line at 0 Hz
  vor: (hz: number) => on.fake.aired(hz + 60, 125_000, on.dsp.synth_vor(125_000, 0, 20, 57, 0, "TST", 3), 0.2),
  aprs: (hz: number) => on.fake.aired(hz, 250_000, on.dsp.synth_aprs(250_000, 0, 0, 3, 10, 20, 3), 0.1),
  ais: (hz: number) => on.fake.aired(hz, 500_000, on.dsp.synth_ais(500_000, hz, 0, 3, 10, 20, 6), 0.1),
  dsc: (hz: number) => on.fake.aired(hz, 240_000, on.dsp.synth_dsc_calls(240_000, hz, 4, 3), 0.1),
  sarsat: (hz: number) => on.fake.aired(hz, 240_000, on.dsp.synth_sarsat(240_000, hz, 3, 2, 10, 20), 0.1),
  // ten seconds of a meteor shower
  trails: (hz: number) => on.fake.aired(hz, 240_000, on.dsp.synth_trails(240_000, hz, hz, 20, 10), 0.1),
  adsb: (hz: number, fs: number) => on.fake.aired(hz, fs, on.dsp.synth_adsb(fs, 0, 0, 1, 10, 20, 5), 0.3),
  vdl2: (hz: number) => on.fake.aired(hz, 250_000, on.dsp.synth_vdl2(250_000, 0, 0, 4, 7), 0.1),
  dmr: (hz: number) => on.fake.aired(hz, 240_000, on.dsp.synth_dmr(240_000, 0, 3, 2), 0.1),
  voice: (hz: number, mode: string) => on.fake.aired(hz, 240_000, on.dsp.synth_voice(mode, 240_000, 0, 2, 5), 0.1),
  sonde: (hz: number) => on.fake.aired(hz, 240_000, on.dsp.synth_rs41(240_000, 0, 600.7, 4, 10, 20, 8), 0.1),
  // 131.525 and 131.725 MHz
  acars: () => on.fake.aired(131.625e6, 2_000_000, on.dsp.synth_acars(2_000_000, 131.625e6, 1, 2.2, 9), 0.1),
  // 8.942 and 8.977 MHz
  hfdl: () => on.fake.aired(8.96e6, 250_000, on.dsp.synth_hfdl(250_000, 2), 0.1),
  // DCF77, MSF, ALS162, e-CzasPL, DCF49 and HGA22 from a full hour on
  timecode: () => on.fake.aired(187.75e3, 432_000, on.dsp.synth_timecode(432_000, 1_796_252_400, 6), 0.1),
  // 490 and 518 kHz
  navtex: () => on.fake.aired(504e3, 96_000, on.dsp.synth_navtex(96_000, 0, 12), 0.1),
  // FT8, FT4, JS8 and WSPR on 20 m, from a full quarter of an hour on
  hams: () => on.fake.aired(14.085e6, 48_000, on.dsp.synth_hams(48_000, 0, 15), 0.1),
  // twelve seconds from the beginning of a picture on 145.8 MHz
  sstv() {
    const rgb = Uint8Array.from({ length: 320 * 256 * 3 }, (_, i) => (i * 7) % 256);
    return on.fake.aired(145.8e6, 48_000, new on.dsp.SstvDemo("Martin M2", rgb, 48_000, 0, 0.5, 60).next(48_000 * 12), 0.1);
  },
  station: (hz: number) => on.fake.aired(hz, 500_000, on.dsp.synth_ism(500_000, 0, 15.5, 4, 1), 0.1),
  remote: (hz: number) => on.fake.aired(hz, 500_000, on.dsp.synth_remote(500_000, 0, 8.8, 4, 1), 0.1),
  meter(hz: number) {
    const cs8 = new Uint8Array(2 * 4 * 1_000_000);
    on.dsp.add_meter(cs8, 1_000_000, hz, 2);
    return on.fake.aired(hz, 1_000_000, cs8, 0.05);
  },
  dab: (hz: number) => on.fake.aired(hz, 2_048_000, on.dsp.synth_dab(0, 0, 0, 1.92, 4), 0.4),
};

/** Europe's VDL2 channels. */
const VDL2 = [136.65e6, 136.7e6, 136.725e6, 136.775e6, 136.8e6, 136.825e6, 136.875e6, 136.975e6];

async function unplug() {
  host.send({ type: "close" });
  await host.post("closed");
  inUse = false;
  assert.deepEqual(host.posts.filter((m) => m.type === "error"), []);
}

/** What the worker of the device monitor is sent, with `freqs` monitored one after another for `ms` each. */
async function monitored(freqs: number[], ms: number): Promise<ToIsm[]> {
  const sent: ToIsm[] = [];
  host.helper = (name, m) => name === "ism.worker" && sent.push(m as ToIsm);
  for (const freqHz of freqs) {
    host.send({ type: "sense", freqHz });
    await host.post("sensing", 5000, (m) => m.freqHz === freqHz);
    await host.clock.run(ms);
  }
  host.helper = () => {};
  return sent;
}

type Dmr = Extract<FromRadio, { type: "dmr" }>;

/** The demo repeater's two calls, and nothing in the other modes. */
async function hearsDmr(freqHz: number) {
  host.send({ type: "dmr", freqHz });
  await host.post("dmrListening", 5000, (m) => m.freqHz === freqHz);
  const codes = (m: Dmr) => m.recent.map((b) => b.cc).filter((cc) => cc !== null);
  const heard = await host.post("dmr", 10_000, (m) => new Set(m.summary.calls.map((c) => c.target)).size === 2 && codes(m).length > 10);
  const { summary, voice } = heard;
  const calls = new Set(summary.calls.map((c) => `${c.source} to ${c.group ? "group " : ""}${c.target}`));
  assert.deepEqual([...calls].sort(), ["2601234 to group 260", "2605555 to 2609999"]);
  assert.ok(codes(heard).every((cc) => cc === 1), `colour codes ${codes(heard)}`);
  assert.deepEqual([voice.modes, voice.calls], [[], []]);
}

/** A call in another mode, which the same session listens for. */
async function hearsVoice(freqHz: number, mode: string, call: string) {
  host.send({ type: "dmr", freqHz });
  // one of which only the end was heard has no names, or one of the two
  const named = (m: Dmr) => m.voice.calls.find((c) => c.from !== null && c.to !== null);
  const heard = await host.post("dmr", 10_000, (m) => named(m) !== undefined);
  const { voice, summary } = heard;
  assert.deepEqual(voice.modes, [mode]);
  assert.equal(`${named(heard)?.from} to ${named(heard)?.to}`, call);
  assert.equal(summary.bursts, 0, `no DMR in ${mode}`);
}

const wholeRow = () => host.post("row", 60_000, (m) => !m.partial);

async function captured(m: ToRadio): Promise<Capture> {
  host.send(m);
  const got = await host.post("capture", 60_000);
  assert.equal(got.id, id);
  return got;
}

function identify(c: Capture, hz: number, widthHz: number): Identified {
  const i = new on.dsp.Identifier();
  const [r] = i.identify(new Uint8Array(c.cs8), c.sampleRate, c.centerHz, Float64Array.of(hz - c.centerHz), Float64Array.of(widthHz), ["x"]) as Identified[];
  i.free();
  return r;
}

/** A VOR's radial, which takes both its subcarriers. Not its name: whether vor.rs reads that depends on when the capture
 *  began, with no radio in between too. */
const bearing = (c: Capture, hz: number) => identify(c, hz, 30e3).vor?.radial_deg ?? Number.NaN;

function rms(x: Int8Array | Float32Array): number {
  let sum = 0;
  for (const v of x) sum += v * v;
  return Math.sqrt(sum / x.length);
}

/** The level of a tone in cs8 (dB, 0 is full scale) and its phase in each of `parts` pieces. */
function tone(cs8: ArrayBuffer, f: number, parts = 1) {
  const x = new Int8Array(cs8);
  const n = Math.floor(x.length / 2 / parts);
  const phases: number[] = [];
  let power = 0;
  for (let p = 0; p < parts; p++) {
    let [re, im] = [0, 0];
    for (let k = p * n; k < (p + 1) * n; k++) {
      const a = -2 * Math.PI * ((f * k) % 1);
      const [c, s] = [Math.cos(a), Math.sin(a)];
      re += x[2 * k] * c - x[2 * k + 1] * s;
      im += x[2 * k] * s + x[2 * k + 1] * c;
    }
    phases.push(Math.atan2(im, re));
    power += (re * re + im * im) / (n * 128) ** 2 / parts;
  }
  return { db: 10 * Math.log10(power), phases };
}

async function receivesPicture(radio: { onAir: unknown[] }, stops: number[]) {
  radio.onAir = [SIGNALS.sstv()];
  host.send({ type: "sstv", freqHz: stops.find((hz) => Math.abs(hz - 145.8e6) < 0.7e6)! });
    // the signal goes round, so the first one may be the end of a picture
    const coming = (m: { summary: SstvSummary }) => m.summary.pictures.find((p) => !p.over);
    const m = await host.post("sstv", 20_000, (m) => m.drawn.some((d) => d.id === coming(m)?.id && d.picture.height > 16));
    const [p, { picture }] = [coming(m)!, m.drawn.find((d) => d.id === coming(m)!.id)!];
    assert.deepEqual([p.hz, p.mode, picture.width, picture.rgba.length], [145.8e6, "Martin M2", 320, 320 * 4 * p.rows]);
    host.send({ type: "stopSstv" });
}

for (const [name, model, sweepFs, native] of [
  ["Airspy R2", "R2", 10e6, 2.5e6],
  ["Airspy Mini", "Mini", 6e6, 3e6],
] as const) {
  const open = () => plug(new on.fake.FakeAirspy(host.clock, model));

  test(`${name} sweeps on the grid it always had, at a gain that suits each step`, { skip }, async () => {
    const { radio, opened } = await open();
    assert.deepEqual({ ...opened }, { type: "opened", name, detail: "AirSpy made up", minHz: 26e6, maxHz: 1800e6 });
    radio.carriers = [{ hz: 95.03e6, amp: 0.02 }, { hz: 104.02e6, amp: 1.5 }]; // one weak, one far too loud at 30 dB
    host.send(scan({}));
    const { grid } = await host.post("grid");
    const asm = new on.dsp.RtlSweep(88e6, 108e6, 100_000, 1024);
    assert.deepEqual(grid, { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() });
    for (let i = 0; i < 6; i++) await wholeRow();
    const { row } = await wholeRow();
    assert.ok(row.every(Number.isFinite));
    const at = (hz: number) => row[Math.floor((hz - grid.startHz) / grid.binHz)];
    // as if every step had run at the same gain, the loud one without clipping
    const apart = at(104.02e6) - at(95.03e6);
    assert.ok(Math.abs(apart - 20 * Math.log10(1.5 / 0.02)) < 3, `${apart} dB apart`);
    assert.ok(at(95.03e6) - at(92e6) > 15, "the weak carrier stands out");
    assert.equal(radio.sampleRate, sweepFs);

    // gain set by hand, a focus, a skipped band, a pause
    const gains: number[] = [];
    host.send({ type: "gains", hackrf: { lna: 0, vga: 0, amp: false, auto: false }, rtlGain: 0 });
    await wholeRow();
    gains.push(radio.gain);
    assert.ok(gains[0] < 6, `${gains[0]} dB`);
    host.send(scan({ rtlGain: 10, focusMhz: [[88, 89]] }));
    await wholeRow();
    radio.tunings.length = 0;
    await wholeRow();
    assert.equal(new Set(radio.tunings).size, 1, "only the step that touches the focus");
    host.send(scan({ rtlGain: 10, skipMhz: [[87, 97]] }));
    await wholeRow();
    radio.tunings.length = 0;
    const skipped = await wholeRow();
    assert.ok(Math.min(...radio.tunings) - sweepFs / 2 > 88e6);
    assert.ok(skipped.row.every(Number.isFinite), "the bins left out keep what was there");
    host.send({ type: "hold", on: true });
    await host.clock.run(300);
    host.posts.length = 0;
    await host.clock.run(2000);
    assert.equal(host.posts.length, 0);
    host.send({ type: "hold", on: false });
    await wholeRow();
    await unplug();
  });

  test(`${name}: captures are recognised`, { skip }, async () => {
    const { radio } = await open();
    radio.onAir = [SIGNALS.fm(98.0e6), SIGNALS.gsm(947.4e6)];
    host.send(scan({}));
    await wholeRow();
    const fm = await captured(capture(98.05e6, 2_280_000, 1.5));
    assert.deepEqual([fm.sampleRate, fm.centerHz, fm.cs8.byteLength], [2_280_000, 98.05e6, 2 * 3_420_000]);
    assert.ok(fm.rms > 10 && fm.rms < 32, `RMS ${fm.rms}`);
    const f = identify(fm, 98.3e6, 200e3);
    assert.equal(f.classification.class, "fm_broadcast");
    assert.equal(f.rds?.ps, "POP FM  ");
    const g = await captured(capture(947.15e6, 13e6 / 6, 2));
    assert.ok(identify(g, 947.4e6, 200e3).gsm, "GSM at 13/6 MS/s, from a weak signal");
    await wholeRow(); // the sweep goes on
    await unplug();
  });

  test(`${name}: long narrow captures and pulses`, { skip }, async () => {
    const { radio } = await open();
    const fs = 2 * native;
    // a pulse of a microsecond every 2 ms, 30 dB over the noise
    const pulses = new Float32Array(2 * Math.round(fs * 0.002));
    pulses.fill(0.2, 0, 2 * Math.round(fs * 1e-6));
    radio.onAir = [SIGNALS.vor(113.7e6), { hz: 1300e6, fs, iq: pulses }];
    const vor = await captured(capture(113.7e6, 125_000, 12, { narrow: true }));
    assert.deepEqual([vor.sampleRate, vor.centerHz], [125_000, 113.7e6]);
    assert.ok(Math.abs(vor.cs8.byteLength / 2 / 125_000 - 12) < 0.1);
    assert.ok(Math.abs(bearing(vor, 113.7e6) - 57) < 2, `radial ${bearing(vor, 113.7e6)}`);
    const some = await captured(capture(1300e6, 2_400_000, 2, { pulses: true }));
    const none = await captured(capture(1350e6, 2_400_000, 2, { pulses: true }));
    assert.ok(some.cs8.byteLength > none.cs8.byteLength + 1000, `${some.cs8.byteLength} bytes of pulses, ${none.cs8.byteLength} without`);
    await unplug();
  });

  test(`${name}: decoders follow a stream`, { skip }, async () => {
    const { radio } = await open();
    radio.onAir = [SIGNALS.aprs(144.8e6), SIGNALS.ais(162.0e6), SIGNALS.dsc(156.5e6), SIGNALS.sarsat(406.05e6), SIGNALS.trails(143.05e6), SIGNALS.adsb(1090e6, 2 * native)];
    host.send({ type: "aprs", freqHz: 144.8e6, around: null });
    assert.equal((await host.post("aprsListening")).freqHz, 144.8e6);
    const aprs = await host.post("aprs", 10_000, (m) => m.packets > 0);
    assert.ok(aprs.stations.length > 0);
    // the map goes on meanwhile, on a grid over all the radio receives
    assert.ok(host.posts.some((m) => m.type === "grid") && host.posts.filter((m) => m.type === "live").length > 3);
    // one replaces another
    host.send({ type: "ais", freqHz: 162.0e6, around: null });
    assert.equal((await host.post("aprsListening")).freqHz, null);
    const ais = await host.post("ais", 10_000, (m) => m.summary.ships.length > 0);
    assert.ok(ais.summary.ships.length > 0);
    host.send({ type: "track", freqHz: 1090e6, around: null });
    const adsb = await host.post("aircraft", 10_000, (m) => m.aircraft.length > 0);
    assert.ok(adsb.frames > 0);
    host.send({ type: "dsc", freqHz: DSC_HZ[0] });
    const dsc = await host.post("dsc", 10_000, (m) => m.summary.calls.length > 0);
    assert.deepEqual([dsc.summary.calls[0].from, dsc.summary.calls[0].channel, dsc.summary.channels], ["261999901", 72, [156.525e6]]);
    host.send({ type: "sarsat", freqHz: 406.05e6 });
    const { summary } = await host.post("sarsat", 10_000, (m) => m.summary.bursts > 0);
    assert.equal(summary.beacons[0].mmsi, "261123456");
    host.send({ type: "trails", freqHz: 143.05e6 });
    const meteors = await host.post("trails", 20_000, (m) => m.news.echoes.length > 0);
    assert.ok(Math.abs(meteors.news.echoes[0].hz - 143.05e6) < 60, JSON.stringify(meteors.news));
    host.send({ type: "stopTrails" });
    await unplug();
  });

  test(`${name}: a picture sent as sound`, { skip }, async () => {
    const { radio, opened } = await open();
    await receivesPicture(radio, sstvStops(opened));
    await unplug();
  });

  test(`${name}: digital voice, a radiosonde, VDL2 and ACARS`, { skip }, async () => {
    const { radio } = await open();
    radio.onAir = [SIGNALS.dmr(439.5e6), SIGNALS.voice(438e6, "NXDN"), SIGNALS.sonde(403e6), SIGNALS.vdl2(136.975e6), SIGNALS.acars()];
    await hearsDmr(439.5e6);
    await hearsVoice(438e6, "NXDN", "1234 to 100");
    host.send({ type: "sonde", freqHz: 403e6, around: null });
    const [sonde] = (await host.post("sondes", 10_000, (m) => m.sondes.length > 0)).sondes;
    assert.deepEqual([sonde.kind, sonde.serial, sonde.last.blocks_ok], ["RS41", "T1234567", sonde.last.blocks]);
    assert.ok(Math.hypot(sonde.last.lat! - 10, sonde.last.lon! - 20) < 0.1);
    host.send({ type: "vdl2", channels: VDL2 });
    const vdl2 = (await host.post("vdl2", 10_000, (m) => m.summary.messages.length > 0)).summary.messages[0];
    assert.ok(vdl2.acars.crc_ok && vdl2.acars.reg.length > 3, JSON.stringify(vdl2));
    // on their own channels alone: samples that clip put a copy three times as far from the middle, on the other side
    host.send({ type: "acars", freqHz: 131.525e6 });
    const acars = (await host.post("acars", 10_000, (m) => m.summary.count > 3)).summary;
    assert.deepEqual(acars.channels_hz, [131.525e6, 131.725e6]);
    assert.ok(acars.messages.every((m) => m.acars.crc_ok));
    await unplug();
  });

  test(`${name}: what the monitor of devices gets`, { skip }, async () => {
    const { radio } = await open();
    radio.carriers = [{ hz: 915.2e6, amp: 0.003 }];
    const sent = await monitored([915e6], 1500);
    assert.equal(sent[0].type, "start");
    assert.deepEqual(sent[0], { type: "start", sampleRate: 2_400_000, offsetHz: 300e3, freqHz: 915e6 });
    const pieces = sent.filter((m) => m.type === "cs8");
    const cs8 = new Uint8Array(await new Blob(pieces.map((m) => m.data as Uint8Array<ArrayBuffer>)).arrayBuffer());
    // every sample there is, in order: as many as the time brings, and a carrier that never jumps
    const seconds = (pieces[pieces.length - 1].at - pieces[0].at) / 1000;
    assert.ok(Math.abs((cs8.length - pieces[0].data.length) / 2 / 2_400_000 - seconds) < 0.002, `${cs8.length} bytes in ${seconds} s`);
    const { phases } = tone(cs8.buffer, 500e3 / 2_400_000, 40);
    assert.ok(Math.max(...phases) - Math.min(...phases) < 0.03, `phase moves by ${Math.max(...phases) - Math.min(...phases)}`);
    // the noise at a few levels, so that what comes later has room; and no more than half the scale for what is there
    const quiet = rms(new Int8Array(cs8.buffer));
    assert.ok(quiet > 4 && quiet < 9, `RMS ${quiet}`);
    radio.carriers = [{ hz: 915.2e6, amp: 0.1 }];
    const loud = (await monitored([915e6], 200)).filter((m) => m.type === "cs8").map((m) => new Int8Array(m.data).reduce((p, v) => Math.max(p, Math.abs(v)), 0));
    assert.ok(Math.max(...loud) > 40 && Math.max(...loud) < 100, `peak ${Math.max(...loud)}`);
    await unplug();
  });

  // one band each, as rtl_433 and the search for LoRa take seconds
  test(`${name}: the monitor of devices reads ${model === "R2" ? "a weather station and a water meter" : "a remote"}`, { skip: skip || noRtl433 }, async () => {
    const { radio } = await open();
    const hz = model === "R2" ? 868.3e6 : 433.92e6;
    radio.onAir = model === "R2" ? [SIGNALS.station(hz), SIGNALS.meter(868.95e6)] : [SIGNALS.remote(hz)];
    // the remote's button is down while the level is probed: that must not leave the monitor deaf
    await host.clock.run(4000 + 300 - (host.clock.now % 4000));
    const [{ events }] = await host.runHelper<FromIsm>(() => import("./radio/ism.worker.ts"), await monitored([hz], 6300), 1);
    const device = (model: string) => events.find((e) => e.model === model);
    if (model === "R2") {
      const station = device("Fineoffset-WH65B");
      assert.deepEqual([station?.id, station?.temperature_C, station?.humidity, station?.mic], [191, 11.8, 78, "CRC"]);
      assert.equal(device("Wireless-MBus")?.id, "20261221");
    } else {
      const remote = device("pulses");
      assert.ok(remote?.bits === 25 && Number(remote.repeats) >= 8, JSON.stringify(events));
    }
    await unplug();
  });

  test(`${name}: FM and DAB play`, { skip }, async () => {
    const { radio } = await open();
    radio.onAir = [SIGNALS.fm(98.3e6), SIGNALS.dab(227.36e6)];
    host.send({ type: "listen", freqHz: 98.3e6, settings: listening({}), deemphasisUs: 50 });
    await host.post("listening");
    const audio = await host.post("audio");
    assert.ok(rms(audio.samples) > 0.01, `audio at ${rms(audio.samples)}`);
    // within the band: the radio stays where it is
    const tuned = radio.tunings.length;
    host.send({ type: "listen", freqHz: 98.6e6, settings: listening({}), deemphasisUs: 50 });
    await host.clock.run(500);
    assert.equal(radio.tunings.length, tuned);
    host.send({ type: "listen", freqHz: 227.36e6, settings: listening({ mode: "dab" }), deemphasisUs: 50 });
    const dab = await host.post("dabStatus", 20_000, (m) => m.status.synced && m.status.services.length > 0);
    assert.ok(dab.status.services.length > 0);
    // a stop goes unannounced, so that it can't end what is played after it
    host.posts.length = 0;
    host.send({ type: "stopListen" });
    await host.clock.run(1000);
    host.send({ type: "listen", freqHz: 98.3e6, settings: listening({}), deemphasisUs: 50 });
    await host.post("audio");
    assert.deepEqual(host.posts.filter((m) => m.type === "listening").map((m) => m.freqHz), [98.3e6]);
    await unplug();
  });

  test(`${name}: a stream has no gaps and nothing from before, and survives a stall`, { skip }, async () => {
    const { radio } = await open();
    radio.carriers = [{ hz: 98.2e6, amp: 0.1 }, { hz: 120.1e6, amp: 0.8 }];
    await captured(capture(120e6, 2_280_000, 0.1)); // somewhere loud first
    const c = await captured(capture(98e6, 2_280_000, 3));
    const { phases, db } = tone(c.cs8, 200e3 / 2_280_000, 60);
    assert.ok(Math.max(...phases) - Math.min(...phases) < 0.01, `phase moves by ${Math.max(...phases) - Math.min(...phases)}`);
    assert.ok(Math.abs(db + 16) < 3, `the tone at ${db} dB`);
    const x = new Int8Array(c.cs8);
    assert.ok(Math.abs(20 * Math.log10(rms(x.subarray(0, 40_000)) / rms(x))) < 0.2, "as loud from the start");
    radio.faults = [undefined, undefined, undefined, undefined, undefined, "hang"] as never;
    const again = await captured(capture(98e6, 2_280_000, 0.5));
    assert.equal(again.cs8.byteLength, 2 * 1_140_000);
    await unplug();
  });

  test(`${name}: neither too loud nor a few levels of noise`, { skip }, async () => {
    const { radio } = await open();
    const share = (c: Capture) => new Int8Array(c.cs8).reduce((s, v) => s + Number(v === 127 || v === -128), 0) / c.cs8.byteLength;
    radio.noiseRms = 0.0005;
    // bursts that short probes miss: 40 ms of every 2 s, 60 dB over the noise
    const bursts = new Float32Array(20_000);
    bursts.fill(0.5, 14_000, 14_400);
    radio.carriers = [{ hz: 100.2e6, amp: 5 }, { hz: 151.2e6, amp: 0.3 }, { hz: 149.9e6, amp: 0.0005 }];
    radio.onAir = [{ hz: 440.1e6, fs: 10_000, iq: bursts }];
    const loud = await captured(capture(100e6, 2_280_000, 0.5));
    assert.ok(share(loud) === 0 && loud.rms > 10 && loud.rms < 32, `RMS ${loud.rms} from a carrier 14 dB over full scale`);
    const quiet = await captured(capture(130e6, 2_280_000, 0.5));
    assert.ok(quiet.rms > 10, `RMS ${quiet.rms} from noise alone`);
    // a strong one just outside the band: gone, and the weak one in it at a good level
    const beside = await captured(capture(150e6, 2_000_000, 0.5));
    assert.ok(beside.rms > 10 && beside.rms < 32, `RMS ${beside.rms} beside a strong carrier`);
    const weak = tone(beside.cs8, -100e3 / 2_000_000).db - 20 * Math.log10(beside.rms / 128);
    assert.ok(weak > -20, `the weak one is ${weak} dB of it`);
    const burst = await captured(capture(440e6, 2_280_000, 1.2));
    assert.ok(share(burst) < 0.005, `${share(burst)} clipped`);
    // and what comes after it there is not left at a level or two
    radio.onAir = [];
    const later = await captured(capture(440e6, 2_280_000, 0.5));
    assert.ok(later.rms > 1.9, `RMS ${later.rms} after a burst`);
    await unplug();
  });
}

for (const model of ["RFOne", "early RFOne"] as const) {
  test(`HydraSDR (${model}) sweeps, captures and plays`, { skip }, async () => {
    const radio = new on.fake.FakeAirspy(host.clock, model);
    const requests: string[] = [];
    host.log = (line) => /^(in|out) /.test(line) && requests.push(line);
    const { opened } = await plug(radio);
    const name = "HydraSDR RFOne";
    assert.deepEqual({ ...opened }, { type: "opened", name, detail: `${name} made up`, minHz: 26e6, maxHz: 1800e6 });
    radio.onAir = [SIGNALS.fm(98.0e6)];
    radio.carriers = [{ hz: 104.02e6, amp: 0.1 }];
    host.send(scan({}));
    const { grid } = await host.post("grid");
    const { row } = await wholeRow();
    assert.equal(radio.sampleRate, 10e6);
    const at = (hz: number) => row[Math.floor((hz - grid.startHz) / grid.binHz)];
    assert.ok(row.every(Number.isFinite) && at(104.02e6) - at(101e6) > 15, "the carrier stands out where it is");
    const fm = await captured(capture(98.05e6, 2_280_000, 1.5));
    assert.equal(radio.sampleRate, 2.5e6);
    assert.equal(identify(fm, 98.3e6, 200e3).rds?.ps, "POP FM  ");
    host.send({ type: "listen", freqHz: 98.3e6, settings: listening({}), deemphasisUs: 50 });
    assert.ok(rms((await host.post("audio")).samples) > 0.01);
    host.send({ type: "stopListen" });
    await unplug();
    const numbers = new Set(requests.map((r) => Number(r.split(" ")[1])));
    assert.ok(numbers.size > 0 && [...numbers].every((n) => n > 0 && n < 28), `requests ${[...numbers]}`);
    // the frequency goes to it in 8 bytes, where an Airspy takes 4
    const frequencies = requests.filter((r) => r.startsWith("out 13 ")).map((r) => r.split(" ")[4]);
    assert.ok(frequencies.length > 0 && frequencies.every((data) => data.length === 16), `${frequencies.slice(0, 3)}`);
  });
}

// each switches its bias tee its own way: an Airspy by a GPIO write, a HydraSDR (also one with Airspy's id) by request 20
for (const [name, model, request] of [
  ["Airspy R2", "R2", 21],
  ["Airspy Mini", "Mini", 21],
  ["HydraSDR RFOne", "RFOne", 20],
  ["Early HydraSDR RFOne", "early RFOne", 20],
] as const) {
  test(`${name}: antenna power is off when it opens, and stays as asked through a stall`, { skip }, async () => {
    const left = new on.fake.FakeAirspy(host.clock, model);
    left.biasTee = true; // as another program left it
    const { radio } = await plug(left);
    assert.equal(radio.biasTee, false);
    // the host's log goes on, and what is sent from now on is kept
    const sent = new Set<number>();
    const note = radio.log;
    radio.log = (line) => (note(line), /^out /.test(line) && sent.add(Number(line.split(" ")[1])));
    host.send({ type: "antennaPower", on: true });
    assert.equal((await host.post("antennaPower")).on, true);
    assert.equal(radio.biasTee, true);
    radio.faults = [undefined, undefined, undefined, undefined, undefined, "hang"] as never;
    await captured(capture(98e6, 2_280_000, 0.5));
    assert.deepEqual(radio.biasTeeWrites, [false, true, true], "put back when the stall opened the radio again");
    host.send({ type: "antennaPower", on: false });
    assert.equal((await host.post("antennaPower")).on, false);
    assert.equal(radio.biasTee, false);
    await unplug();
    assert.ok(sent.has(request) && !sent.has(request === 20 ? 21 : 20), `requests ${[...sent]}`);
  });
}

for (const [model, lowest] of [["R2", 26_406_250], ["Mini", 26_156_250], ["RFOne", 26_406_250]] as const) {
  test(`${model} at the bottom of its range: a stream stays where the tuner can be, and says where`, { skip }, async () => {
    const { radio, opened } = await plug(new on.fake.FakeAirspy(host.clock, model));
    radio.carriers = [{ hz: opened.minHz + 10e3, amp: 0.1 }, { hz: 100.3e6, amp: 0.1 }];
    await captured(capture(100e6, 2_280_000, 0.1)); // where it would stay
    const c = await captured(capture(opened.minHz - 250e3, 2_280_000, 0.2));
    assert.equal(c.centerHz, lowest);
    assert.ok(tone(c.cs8, (opened.minHz + 10e3 - lowest) / 2_280_000).db > -20, "the carrier is where that says");
    const narrow = await captured(capture(opened.minHz, 125_000, 0.5, { narrow: true }));
    assert.equal(narrow.centerHz, opened.minHz);
    assert.ok(tone(narrow.cs8, 10e3 / 125_000).db > -20);
    host.send(scan({ loMhz: 20, hiMhz: 40 }));
    assert.equal((await host.post("grid")).grid.startHz, opened.minHz);
    assert.ok((await wholeRow()).row.every(Number.isFinite));
    await unplug();
  });
}

const FS_HF = [912_000, 768_000, 456_000, 384_000, 256_000, 192_000];
for (const [name, rates] of [["Airspy HF+", FS_HF], ["Airspy HF+ with 768 kS/s alone", [768_000]]] as const) {
  const open = () => plug(new on.fake.FakeAirspyHf(host.clock, [...rates]));

  test(`${name} sweeps around its gap`, { skip }, async () => {
    const { radio, opened } = await open();
    assert.deepEqual([opened.minHz, opened.maxHz, opened.gap], [10e3, 260e6, [31e6, 60e6]]);
    const fs = rates.length === 1 ? 768e3 : 456e3; // its fastest low-IF rate, or what there is
    radio.carriers = [{ hz: 30.8e6, amp: 0.02 }, { hz: 61.3e6, amp: 0.05 }];
    host.send(scan({ loMhz: 29, hiMhz: 62, binHz: 25_000 }));
    const { grid } = await host.post("grid");
    const asm = new on.dsp.RtlSweep(29e6, 62e6, 25_000, 256);
    assert.deepEqual(grid, { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() });
    const { row } = await wholeRow();
    assert.equal(radio.sampleRate, fs);
    const reach = (fs * 0.95 * asm.usable()) / 2;
    assert.ok(radio.tunings.every((hz) => hz + reach <= 31.001e6 || hz - reach >= 59.999e6), "no step reaches into the gap");
    const hz = (i: number) => grid.startHz + (i + 0.5) * grid.binHz;
    // (a step's own edges show a little beyond where it counts)
    row.forEach((v, i) => (hz(i) > 31e6 && hz(i) < 31.08e6) || (hz(i) > 59.92e6 && hz(i) < 60e6) || assert.equal(Number.isFinite(v), !(hz(i) > 31.08e6 && hz(i) < 59.92e6), `${hz(i) / 1e6} MHz`));
    const peak = (lo: number, hi: number) => hz(row.reduce((b, v, i) => (hz(i) > lo && hz(i) < hi && v > (row[b] ?? -Infinity) ? i : b), -1));
    assert.ok(Math.abs(peak(29.1e6, 31e6) - 30.8e6) < 25e3 && Math.abs(peak(60.1e6, 62e6) - 61.3e6) < 25e3);
    // steps left out are filled in, the gap is not
    host.send(scan({ loMhz: 29, hiMhz: 62, binHz: 25_000, focusMhz: [[29, 29.2]] }));
    const focused = (await wholeRow()).row;
    assert.ok(Number.isFinite(focused[focused.length - 5]) && Number.isNaN(focused[focused.length >> 1]));
    // nothing of it in reach: it waits
    host.send(scan({ loMhz: 40, hiMhz: 55 }));
    await host.clock.run(1000);
    host.posts.length = 0;
    await host.clock.run(5000);
    assert.equal(host.posts.length, 0);
    await unplug();
  });

  test(`${name}: narrow signals are captured, played and decoded`, { skip }, async () => {
    const { radio } = await open();
    radio.onAir = [SIGNALS.fm(98.0e6), SIGNALS.vor(113.7e6), SIGNALS.aprs(144.8e6), SIGNALS.ais(162.0e6), SIGNALS.vdl2(136.975e6)];
    const fm = await captured(capture(98.15e6, 912_000, 1.5));
    assert.ok(Math.abs(fm.centerHz - 98.15e6) < 1000, "where it really is, near the kHz asked for");
    const f = identify(fm, 98.3e6, 200e3);
    assert.equal(f.classification.class, "fm_broadcast");
    assert.equal(f.rds?.ps, "POP FM  ");
    const vor = await captured(capture(113.7e6, 125_000, 12, { narrow: true }));
    assert.ok(Math.abs(bearing(vor, 113.7e6) - 57) < 2, `radial ${bearing(vor, 113.7e6)}`);

    host.send({ type: "listen", freqHz: 98.3e6, settings: listening({}), deemphasisUs: 50 });
    assert.ok(rms((await host.post("audio")).samples) > 0.01);
    host.send({ type: "aprs", freqHz: 144.8e6, around: null });
    assert.ok((await host.post("aprs", 10_000, (m) => m.packets > 0)).stations.length > 0);
    host.send({ type: "ais", freqHz: 162.0e6, around: null });
    assert.ok((await host.post("ais", 10_000, (m) => m.summary.ships.length > 0)).summary.ships.length > 0);
    host.send({ type: "vdl2", channels: VDL2 });
    const v = await host.post("vdl2", 10_000, (m) => m.summary.frames > 0);
    assert.ok(v.summary.frames > 0, "the channel farthest from the middle");
    const centre = radio.tunings[radio.tunings.length - 1];
    assert.ok(VDL2.every((hz) => Math.abs(hz - centre) >= 24e3 && Math.abs(hz - centre) < 300e3), `${centre}`);
    await unplug();
  });

  test(`${name}: aircraft on short waves`, { skip }, async () => {
    const { radio, opened } = await open();
    const [freqHz] = hfdlStops(opened, 400e3);
    radio.onAir = [SIGNALS.hfdl()];
    host.send({ type: "hfdl", freqHz });
    const h = await host.post("hfdl", 20_000, (m) => m.summary.bursts > 1);
    assert.equal(h.freqHz, freqHz);
    assert.deepEqual(h.summary.channels_hz, [8.942e6, 8.977e6]);
    // the stop that follows takes the place of this one
    host.posts.length = 0;
    host.send({ type: "hfdl", freqHz: 5.4e6 });
    await host.post("hfdlListening", 10_000, (m) => m.freqHz === 5.4e6);
    assert.ok(!host.posts.some((m) => m.type === "hfdlListening" && m.freqHz === null));
    await unplug();
  });

  test(`${name}: time signals on long waves`, { skip }, async () => {
    const { radio, opened } = await open();
    const freqHz = timecodeTuning(opened);
    radio.onAir = [SIGNALS.timecode()];
    host.send({ type: "timecode", freqHz });
    // a whole time every three or ten seconds; the others take a minute for it, but their seconds show at once
    const { summary } = await host.post("timecode", 20_000, (m) => m.summary.stations.length > 2 && m.summary.beats.length > 2);
    const stations = summary.stations.sort((a, b) => a.hz - b.hz);
    assert.deepEqual(stations.map((s) => [s.id, s.hz, s.offset_min, s.summer]), [["DCF49", 129.1e3, 60, false], ["HGA22", 135.6e3, 60, false], ["e-CzasPL", 225e3, 60, false]]);
    assert.ok(stations.every((s) => Math.abs(s.unix_s - 1_796_252_400) <= 6));
    assert.deepEqual(summary.beats.map((b) => b.id), ["MSF", "DCF77", "ALS162"]);
    host.send({ type: "stopTimecode" });
    await unplug();
  });

  test(`${name}: NAVTEX on both its channels`, { skip }, async () => {
    const { radio, opened } = await open();
    const [freqHz, ...more] = navtexStops(opened);
    assert.deepEqual(more, []);
    radio.onAir = [SIGNALS.navtex()];
    host.send({ type: "navtex", freqHz });
    // twelve seconds over and over: the beginnings, once a message was heard from its name on
    const named = (s: NavtexSummary) => ["FA12", "LA07"].map((id) => s.messages.find((m) => m.id === id && m.text.length > 9));
    const { summary } = await host.post("navtex", 30_000, (m) => named(m.summary).every(Boolean));
    assert.deepEqual(summary.on_air.map((s) => s.hz), [490e3, 518e3]);
    const [warning, harbour] = named(summary);
    assert.deepEqual([warning?.hz, harbour?.hz, warning?.lost, harbour?.lost], [518e3, 490e3, 0, 0]);
    assert.ok(warning!.text.startsWith("291130 UTC") && harbour!.text.startsWith("DEMO HARB"), JSON.stringify(summary.messages));
    host.send({ type: "stopNavtex" });
    await unplug();
  });

  test(`${name}: radio amateurs in FT8, FT4 and JS8`, { skip }, async () => {
    const { radio, opened } = await open();
    const [freqHz] = hamsStops(opened);
    radio.onAir = [SIGNALS.hams()];
    host.send({ type: "hams", freqHz });
    const { summary } = await host.post("hams", 40_000, (m) => ["ft8", "ft4", "js8"].every((mode) => m.summary.stations.some((s) => s.mode === mode)));
    assert.ok(summary.stations.every((s) => s.dial_hz === { ft8: 14_074e3, ft4: 14_080e3, js8: 14_078e3, wspr: 0 }[s.mode] && s.text?.includes(s.call)), JSON.stringify(summary));
    host.send({ type: "stopHams" });
    await unplug();
  });

  test(`${name}: a picture sent as sound`, { skip }, async () => {
    const { radio, opened } = await open();
    await receivesPicture(radio, sstvStops(opened, AIRSPYHF.maxWidthHz));
    await unplug();
  });

  test(`${name}: digital voice`, { skip }, async () => {
    const { radio } = await open();
    const modes = ["D-STAR", "YSF", "P25", "NXDN", "dPMR", "M17"];
    const calls = ["N0CALL/DEMO to CQCQCQ", "N0CALL to ALL", "1234567 to 101", "1234 to 100", "1230021 to 12300**", "N0CALL to ALL"];
    const channel = (i: number) => 145.2e6 + i * 1e6;
    radio.onAir = [SIGNALS.dmr(160e6), ...modes.map((mode, i) => SIGNALS.voice(channel(i), mode))];
    await hearsDmr(160e6);
    assert.equal(radio.sampleRate, rates.length === 1 ? 768e3 : 456e3);
    for (const [i, call] of calls.entries()) await hearsVoice(channel(i), modes[i], call);
    await unplug();
  });

  test(`${name}: at the edge of its gap, and what it can't do`, { skip }, async () => {
    const { radio } = await open();
    host.send({ type: "listen", freqHz: 60.05e6, settings: listening({ mode: "nfm", bandwidthHz: 12.5e3 }), deemphasisUs: 50 });
    await host.post("audio");
    assert.equal(radio.tunings[radio.tunings.length - 1], 60.16e6, "from above");
    host.send({ type: "stopListen" });
    host.send(capture(45e6, 912_000, 0.5));
    assert.match((await host.post("captureFailed")).message, /does not tune to 45 MHz/);
    host.send(capture(100e6, 2_280_000, 0.5));
    assert.match((await host.post("captureFailed")).message, /2\.28 MS\/s is more than Airspy HF\+ delivers/);
    await unplug();
  });
}

test("DMR reads every burst at the rate each radio gives it", { skip }, () => {
  for (const { label, rates } of [on.airspy, on.hf]) {
    const { fs, offsetHz } = rates.decoder;
    let read = 0;
    let wrong = 0;
    for (let seed = 1; seed <= 3; seed++) {
      const d = new on.dsp.DmrListener(fs, offsetHz);
      d.push(on.dsp.synth_dmr(fs, offsetHz, 3, seed).subarray(2 * Math.round(0.0137 * seed * fs)));
      const codes = (d.recent() as Dmr["recent"]).filter((b) => b.cc !== null);
      read += codes.length;
      wrong += codes.filter((b) => b.cc !== 1).length;
      d.free();
    }
    assert.ok(read > 60 && wrong === 0, `${label}, ${fs / 1e3} kS/s: ${wrong} of ${read} wrong`);
  }
});

test("the step plan leaves out what was asked and what can't be tuned to", { skip }, () => {
  const plan = on.stepPlan(29e6, 63e6, 1e6, [], [], [31e6, 60e6]);
  assert.deepEqual(plan, { centers: [29.5e6, 30.5e6, 60.5e6, 61.5e6, 62.5e6], gaps: false });
  // the last step below the gap moves down rather than reach into it
  assert.deepEqual(on.stepPlan(29.4e6, 60e6, 1e6, [], [], [31e6, 60e6]).centers, [29.9e6, 30.5e6]);
  assert.deepEqual(on.stepPlan(29e6, 63e6, 1e6, [[60, 61]], [], [31e6, 60e6]), { centers: [60.5e6], gaps: true });
  assert.deepEqual(on.stepPlan(88e6, 91e6, 1e6, [], [[88.9, 90.2]]), { centers: [88.5e6, 90.5e6], gaps: true });
});

// Last in the file: the tests here share one virtual clock, and some of them depend on what ran before them.
test("a radio told its clock error tunes beside to land on the channel, and keeps measuring its whole error", { skip }, async () => {
  const { radio } = await plug(new on.fake.FakeAirspy(host.clock, "R2"));
  // a radio 15 ppm fast hears a cell on 947.4 MHz where this one, exact, hears it 15 ppm lower
  const ppm = 15;
  radio.onAir = [SIGNALS.gsm(947.4e6 / (1 + ppm * 1e-6))];
  const before = await captured(capture(947.15e6, 13e6 / 6, 2));
  const plain = radio.tunings.at(-1)!;
  assert.equal(before.ppm, undefined);
  const off = clockReading(identify(before, 947.4e6, 200e3), 0);
  assert.ok(off && Math.abs(off.ppm - ppm) < 0.3, JSON.stringify(off));
  host.send({ type: "clock", ppm });
  const after = await captured(capture(947.15e6, 13e6 / 6, 2));
  // asked for 14.2 kHz less, to be on 947.15 MHz, which the capture says
  assert.ok(Math.abs(plain - radio.tunings.at(-1)! - (947.15e6 * ppm * 1e-6) / (1 + ppm * 1e-6)) < 2, String(radio.tunings.at(-1)));
  assert.equal(after.ppm, ppm);
  assert.ok(Math.abs(after.centerHz - 947.15e6) < 1, String(after.centerHz));
  const r = identify(after, 947.4e6, 200e3);
  assert.ok(r.gsm && Math.abs(r.freq_hz! - 947.4e6) < 50, `on ${r.freq_hz}`);
  // the correction is added to what is left over, not counted twice
  const still = clockReading(r, 0, after.ppm);
  assert.ok(still && Math.abs(still.ppm - ppm) < 0.3, JSON.stringify(still));
  // closed and opened again by the same worker, it tunes as asked until the app tells it its clock
  host.send({ type: "close" });
  await host.post("closed");
  host.send({ type: "open", vendorId: radio.vendorId, productId: radio.productId, serial: "fake" });
  await host.post("opened");
  const reopened = await captured(capture(947.15e6, 13e6 / 6, 0.5));
  assert.equal(reopened.ppm, undefined);
  assert.equal(radio.tunings.at(-1), plain);
  await unplug();
});
