// node --experimental-strip-types --test src/radios.test.ts
// What each kind of radio declares, written out: a change to a shared part (radio/spec.ts) or to the order of the
// registry must not change a radio unnoticed. Radio ids and gain keys are saved, so those must not change at all.
import assert from "node:assert/strict";
import { test } from "node:test";

import type { ScanSettings } from "./radio/protocol.ts";
import { DEFAULT_RADIO, DEMO, kindOf, kindOfId, lnaSteps, RADIO_KINDS, RADIOS, sweepsFrom } from "./radio/radios.ts";
import { aside, nearest, nearestStep, reaches, unreached, type Range } from "./radio/spec.ts";

const EVERYTHING = ["listen", "capture", "record", "track", "sense", "aprs", "dmr", "sonde", "vdl2", "acars", "ais", "dsc", "sarsat", "trails", "hydrogen", "hydrogen", "galileo", "meteor", "geosat", "sstv", "safetynet", "aero"];
/** What reaches short waves. */
const SHORT_WAVES = ["hfdl", "navtex", "fax", "hams"];
/** What only a radio that reaches long waves may offer. */
const LONG_WAVES = ["timecode"];
const RTL_IDS =
  "0bda:2832 0bda:2838 0413:6680 0413:6f0f 0458:707f 0ccd:00a9 0ccd:00b3 0ccd:00b4 0ccd:00b5 0ccd:00b7 0ccd:00b8 0ccd:00b9 " +
  "0ccd:00c0 0ccd:00c6 0ccd:00d3 0ccd:00d7 0ccd:00e0 1554:5020 15f4:0131 15f4:0133 185b:0620 185b:0650 185b:0680 1b80:d393 " +
  "1b80:d394 1b80:d395 1b80:d397 1b80:d398 1b80:d39d 1b80:d3a4 1b80:d3a8 1b80:d3af 1b80:d3b0 1d19:1101 1d19:1102 1d19:1103 " +
  "1d19:1104 1f4d:a803 1f4d:b803 1f4d:c803 1f4d:d286 1f4d:d803";

const EXPECTED = {
  hackrf: {
    name: "HackRF",
    usb: "1d50:6089 1d50:604b 1d50:cc15",
    // the only one wide enough for a whole TV channel, for a camera's FM and for all of the airband
    features: [...EVERYTHING, ...SHORT_WAVES, ...LONG_WAVES, "tv", "dvbs", "picture", "camera", "airband"],
    sweep: { software: false, minSweeps: 20, lookMs: 30_000, checkDb: 10, detectorSweeps: 120, fingerprintSweeps: 20, spareOrder: 1 },
    capture: { narrow: { sampleRate: 4_560_000, seconds: 1.5, span: 2_000_000 }, gsmSpan: 1_400_000, wide: true, inSession: false },
    maxRecordFs: 20_000_000,
    clockSpurs: true,
    lna: [0, 8, 16, 24, 32, 40],
    antennaPower: { volts: 3.3 },
    worker: "hackrf.worker.ts",
  },
  rtlsdr: {
    name: "RTL-SDR",
    usb: RTL_IDS,
    // television by the demodulator in the stick, which knows DVB-T only
    features: [...EVERYTHING, ...SHORT_WAVES, "picture", "dvbt", "dvbs"],
    sweep: { software: true, minSweeps: 1, lookMs: 0, checkDb: 6, detectorSweeps: 20, fingerprintSweeps: 3, spareOrder: 0 },
    capture: { narrow: { sampleRate: 2_280_000, seconds: 1.5, span: 1_200_000 }, gsmSpan: 1_000_000, wide: false, dvbt: true, inSession: true },
    maxRecordFs: 2_560_000,
    clockSpurs: false,
    antennaPower: { volts: 4.5, someModels: true },
    shortWaves: ["direct", 100e6, 120e6, 125e6],
    worker: "rtlsdr.worker.ts",
  },
  airspy: {
    name: "Airspy",
    usb: "1d50:60a1",
    features: [...EVERYTHING, "picture", "dvbs"],
    sweep: { software: true, minSweeps: 1, lookMs: 0, checkDb: 6, detectorSweeps: 20, fingerprintSweeps: 3, spareOrder: 0 },
    capture: { narrow: { sampleRate: 2_280_000, seconds: 1.5, span: 1_200_000 }, gsmSpan: 1_000_000, wide: false, inSession: true },
    maxRecordFs: 2_500_000,
    clockSpurs: false,
    antennaPower: { volts: 4.5 },
    shortWaves: [100e6, 120e6, 125e6],
    worker: "airspy.worker.ts",
  },
  airspyhf: {
    name: "Airspy HF+",
    usb: "03eb:800c",
    features: ["listen", "capture", "record", "aprs", "dmr", "vdl2", ...SHORT_WAVES, "ais", "dsc", "trails", "meteor", "sstv", ...LONG_WAVES],
    sweep: { software: true, minSweeps: 1, lookMs: 0, checkDb: 6, detectorSweeps: 20, fingerprintSweeps: 3, spareOrder: 0 },
    capture: { narrow: { sampleRate: 912_000, seconds: 1.5, span: 140_000 }, shiftHz: 150_000, gsmSpan: 0, wide: false, inSession: true },
    maxWidthHz: 400_000,
    maxRecordFs: 912_000,
    clockSpurs: false,
    antennaPower: null,
    worker: "airspyhf.worker.ts",
  },
  hydrasdr: {
    name: "HydraSDR",
    usb: "38af:0001 1d50:60a1",
    product: /hydrasdr/i,
    features: [...EVERYTHING, "picture", "dvbs"],
    sweep: { software: true, minSweeps: 1, lookMs: 0, checkDb: 6, detectorSweeps: 20, fingerprintSweeps: 3, spareOrder: 0 },
    capture: { narrow: { sampleRate: 2_280_000, seconds: 1.5, span: 1_200_000 }, gsmSpan: 1_000_000, wide: false, inSession: true },
    maxRecordFs: 2_500_000,
    clockSpurs: false,
    antennaPower: { volts: 4.5 },
    shortWaves: [100e6, 120e6, 125e6],
    worker: "hydrasdr.worker.ts",
  },
};
type Kind = keyof typeof EXPECTED;
const KINDS = Object.keys(EXPECTED) as Kind[];

const ids = (s: string) => s.split(" ").map((x) => x.split(":").map((h) => parseInt(h, 16))).map(([vendorId, productId]) => ({ vendorId, productId }));

/** The script a worker is started from, without starting it. */
function script(start: () => Worker): string {
  const had = globalThis.Worker;
  let url = "";
  globalThis.Worker = class {
    constructor(u: string | URL, o?: WorkerOptions) {
      assert.equal(o?.type, "module");
      url = String(u);
    }
  } as unknown as typeof Worker;
  try {
    start();
  } finally {
    globalThis.Worker = had;
  }
  return url.slice(url.lastIndexOf("/") + 1);
}

for (const kind of KINDS) {
  test(`${EXPECTED[kind].name} declares what it always did`, () => {
    const { usb, features, sweep, worker, ...rest } = RADIOS[kind];
    const { gainKey: _, ...numbers } = sweep;
    assert.deepEqual({ ...rest, usb, features: [...features], sweep: numbers, worker: script(worker) }, { ...EXPECTED[kind], usb: ids(EXPECTED[kind].usb) });
  });
}

test("a USB device is of the kind that has its ids", () => {
  for (const kind of KINDS) for (const d of ids(EXPECTED[kind].usb)) assert.equal(kindOf({ ...d, productName: EXPECTED[kind].name }), kind);
  // an early HydraSDR has Airspy's id: its product string tells, and without one it is an Airspy
  const shared = { vendorId: 0x1d50, productId: 0x60a1 };
  assert.equal(kindOf({ ...shared, productName: "HYDRASDR" }), "hydrasdr");
  for (const productName of ["AIRSPY", "AIRSPY MINI", null]) assert.equal(kindOf({ ...shared, productName }), "airspy");
  assert.equal(kindOf({ vendorId: 0x38af, productId: 0x0001 }), "hydrasdr");
  assert.equal(kindOf({ vendorId: 0x1d50, productId: 0x6088 }), null);
  assert.equal(kindOf({ vendorId: 0x03eb, productId: 0x6089 }), null);
});

test("Chrome's chooser and the lists of radios keep their order", () => {
  assert.deepEqual(RADIO_KINDS.filter((k) => k in EXPECTED), ["hackrf", "rtlsdr", "airspy", "airspyhf", "hydrasdr"]);
});

test("a radio's id tells its kind", () => {
  for (const kind of KINDS) {
    assert.equal(kindOfId(kind), kind);
    assert.equal(kindOfId(`${kind}-2`), kind);
    assert.equal(kindOfId(`${kind}-13`), kind);
  }
  for (const id of ["", "hackrf-", "hackrf-x", "hackrf-2-3", "HackRF", "airspyhfx", "toString", "e12"]) assert.equal(kindOfId(id), null, id);
});

test("a fingerprint's key says the gain the radio sweeps at", () => {
  const keys = (hackrf: ScanSettings["hackrf"], rtlGain: number | null) =>
    KINDS.map((k) => RADIOS[k].sweep.gainKey({ loMhz: 1, hiMhz: 6000, binHz: 100_000, hackrf, rtlGain }));
  assert.deepEqual(keys({ lna: 40, vga: 30, amp: false, auto: true }, null), ["32/20/0", "agc", "agc", "agc", "agc"]);
  assert.deepEqual(keys({ lna: 40, vga: 30, amp: true, auto: true }, 30), ["auto/1", "30", "30", "30", "30"]);
  assert.deepEqual(keys({ lna: 24, vga: 16, amp: false, auto: false }, 0), ["24/16/0", "0", "0", "0", "0"]);
  assert.deepEqual(keys({ lna: 24, vga: 16, amp: true, auto: false }, 12.5), ["24/16/1", "12.5", "12.5", "12.5", "12.5"]);
});

test("a range with a gap: what is reached, where to tune beside a signal, and what is left dark", () => {
  const hf: Range = { minHz: 10e3, maxHz: 260e6, gap: [31e6, 60e6] };
  const stick: Range = { minHz: 24e6, maxHz: 1766e6 };
  assert.deepEqual([5e3, 7e6, 31e6, 40e6, 60e6, 260e6, 261e6].map((hz) => reaches(hf, hz)), [false, true, true, false, true, true, false]);
  assert.equal(aside(hf, 100e6, 150e3), 99.85e6);
  assert.equal(aside(hf, 60.1e6, 150e3), 60.25e6, "above, where it does not tune below");
  assert.equal(aside(stick, 40.1e6, 150e3), 39.95e6);
  assert.equal(aside(hf, 100e3, 150e3), 250e3, "nor below 0 Hz");
  assert.deepEqual([1e3, 7e6, 40e6, 50e6, 300e6].map((hz) => nearest(hf, hz)), [10e3, 7e6, 31e6, 60e6, 260e6]);
  assert.equal(nearest(stick, 40e6), 40e6);
  assert.deepEqual(unreached([hf]), [[0, 10e3], [31e6, 60e6], [260e6, Infinity]]);
  assert.deepEqual(unreached([hf, stick]), [[0, 10e3], [1766e6, Infinity]], "the stick fills the gap");
});

test("several radios: where the whole band begins, and the steps of the LNA that do something", () => {
  const one = { kind: "hackrf", minHz: 1e6, maxHz: 6000e6 } as const;
  const pro = { ...one, minHz: 100e3, lna: [0, 17, 33] };
  const stick = { kind: "rtlsdr", minHz: 24e6, maxHz: 1766e6 } as const;
  const hf = { kind: "airspyhf", minHz: 10e3, maxHz: 260e6 } as const;
  const opening = { kind: "hackrf", minHz: 0, maxHz: 0 } as const;
  const all = [[], [opening], [one], [pro], [stick], [hf], [stick, one], [pro, one, stick, opening]];
  assert.deepEqual(all.map(sweepsFrom), [1e6, 1e6, 1e6, 100e3, 24e6, 1e6, 1e6, 100e3]);
  const usual = [0, 8, 16, 24, 32, 40];
  assert.deepEqual([[], [stick], [one], [pro], [pro, stick], [pro, one], [one, pro]].map(lnaSteps), [usual, usual, usual, pro.lna, pro.lna, usual, usual]);
  // what a Pro does with the steps of a One
  assert.deepEqual(usual.map((db) => nearestStep(pro.lna, db)), [0, 0, 17, 17, 33, 33]);
});

test("the demo and results without a radio are HackRF's", () => {
  assert.equal(DEMO.kind, "hackrf");
  assert.equal(script(DEMO.worker), "demo.worker.ts");
  assert.equal(DEFAULT_RADIO, "hackrf");
});
