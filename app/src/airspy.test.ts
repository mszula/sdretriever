// node --experimental-strip-types --test src/airspy.test.ts
// The Airspy drivers (one runs HydraSDR too) against a fake USB device (requests as libairspy and libairspyhf send them)
// and the real→IQ conversion against what the arithmetic says it must do.
import assert from "node:assert/strict";
import { test } from "node:test";

import { AIRSPY_GAIN_STEPS, Airspy, IqConverter, rawToFloat } from "./radio/airspy.ts";
import { AirspyHf, hfToFloat } from "./radio/airspyhf.ts";

/** Power at `f` cycles per sample of interleaved IQ, normalised by length. */
function power(iq: Float32Array, f: number, from = 0): number {
  let re = 0;
  let im = 0;
  const n = iq.length / 2;
  for (let k = from; k < n; k++) {
    const a = -2 * Math.PI * f * k;
    const [c, s] = [Math.cos(a), Math.sin(a)];
    re += iq[2 * k] * c - iq[2 * k + 1] * s;
    im += iq[2 * k] * s + iq[2 * k + 1] * c;
  }
  return (re * re + im * im) / (n - from) ** 2;
}

/** A real tone at `f` cycles per raw sample. */
const tone = (n: number, f: number, amp = 0.5) => Float32Array.from({ length: n }, (_, i) => amp * Math.cos(2 * Math.PI * f * i));

test("a real tone above a quarter of the raw rate comes out below the IQ centre, its image 40 dB down", () => {
  const n = 1 << 14;
  const d = 0.05; // per raw sample: 0.1 per IQ sample
  const x = tone(n, 0.25 + d);
  new IqConverter().process(x);
  const at = power(x, -2 * d, 64);
  const image = power(x, 2 * d, 64);
  assert.ok(Math.abs(Math.sqrt(at) - 0.25) < 0.01, `amplitude ${Math.sqrt(at)}`); // half the real amplitude
  assert.ok(10 * Math.log10(at / image) > 40, `image only ${10 * Math.log10(at / image)} dB down`);
});

test("the converter keeps its state between pieces", () => {
  const x = tone(4096, 0.31);
  const whole = x.slice();
  new IqConverter().process(whole);
  const c = new IqConverter();
  const parts = x.slice();
  for (const [a, b] of [[0, 1024], [1024, 1028], [1028, 4096]]) c.process(parts.subarray(a, b));
  assert.deepEqual(parts, whole);
});

test("DC from the ADC is taken out", () => {
  const x = Float32Array.from({ length: 8192 }, () => 0.3);
  new IqConverter().process(x);
  assert.ok(Math.abs(x[8190]) < 1e-3 && Math.abs(x[8191]) < 1e-3, `${x[8190]}, ${x[8191]}`);
});

test("raw 12-bit words and HF+ pairs become floats", () => {
  const raw = new DataView(new Uint16Array([0x800, 0xfff, 0x000, 0xf800]).buffer);
  const f = new Float32Array(4);
  assert.equal(rawToFloat(raw, f), 4);
  assert.deepEqual([...f], [0, 2047 / 2048, -1, 0]); // the top nibble is not part of the sample
  const pairs = new DataView(new Int16Array([100, -200, -32768, 16384]).buffer); // Q, I, Q, I
  const iq = new Float32Array(4);
  assert.equal(hfToFloat(pairs, iq, 0, 2), 4);
  assert.deepEqual([...iq], [-400 / 32768, 200 / 32768, 0.5 * 2, -2]);
});

type Call = { dir: "in" | "out"; request: number; value: number; index: number; data?: number[]; length?: number };

/** Enough of a USBDevice for the drivers: logs control requests, answers IN ones from `answer`. */
function fakeUsb(answer: (c: Call) => number[] | DataView, productName = "AIRSPY") {
  const calls: Call[] = [];
  const dv = (a: number[] | DataView) => (a instanceof DataView ? a : new DataView(new Uint8Array(a).buffer));
  const usb = {
    opened: false,
    productName,
    serialNumber: "AIRSPY SN:0000000000000001",
    configuration: null as { configurationValue: number } | null,
    async open() {
      this.opened = true;
    },
    async close() {},
    async selectConfiguration(v: number) {
      this.configuration = { configurationValue: v };
    },
    async claimInterface() {},
    async releaseInterface() {},
    async clearHalt() {},
    async controlTransferOut(s: USBControlTransferParameters, data: Uint8Array) {
      calls.push({ dir: "out", request: s.request, value: s.value, index: s.index, data: [...data] });
      return { status: "ok", bytesWritten: data.length };
    },
    async controlTransferIn(s: USBControlTransferParameters, length: number) {
      const c: Call = { dir: "in", request: s.request, value: s.value, index: s.index, length };
      calls.push(c);
      return { status: "ok", data: dv(answer(c)) };
    },
    async transferIn(_ep: number, length: number) {
      const w = new Uint16Array(length / 2).fill(0x800);
      return { status: "ok", data: new DataView(w.buffer) };
    },
  };
  return { usb: usb as unknown as USBDevice, calls };
}

const u32 = (...v: number[]) => [...new Uint8Array(new Uint32Array(v).buffer)];

test("Airspy: opens, picks a rate by index, tunes little-endian, sets linearity gain like libairspy", async () => {
  const { usb, calls } = fakeUsb((c) => (c.request === 25 ? (c.index === 0 ? u32(2) : u32(10e6, 2.5e6)) : [1]));
  const a = await Airspy.open(usb);
  assert.deepEqual(a.sampleRates, [10e6, 2.5e6]);
  assert.equal(a.model, "Airspy R2");
  assert.deepEqual(
    calls.map((c) => [c.dir, c.request, c.value, c.index]),
    [["out", 1, 0, 0], ["in", 25, 0, 0], ["in", 25, 0, 2], ["in", 26, 0, 0], ["in", 10, 0, 0]],
  );
  calls.length = 0;
  await a.setSampleRate(2.5e6);
  await a.setFrequency(100.1e6);
  await a.setGain(AIRSPY_GAIN_STEPS - 1);
  await a.setGain(null);
  assert.deepEqual(calls[0], { dir: "in", request: 12, value: 0, index: 1, length: 1 });
  assert.deepEqual(calls[1].data, u32(100_100_000));
  // the top step: mixer and LNA AGC off, then VGA 13, mixer 12, LNA 14
  assert.deepEqual(calls.slice(2, 7).map((c) => [c.request, c.index]), [[18, 0], [17, 0], [16, 13], [15, 12], [14, 14]]);
  assert.deepEqual(calls.slice(7).map((c) => [c.request, c.index]), [[17, 1], [18, 1], [16, 5]]);
  await assert.rejects(a.setSampleRate(6e6), /no 6 MS\/s/);
});

test("Airspy: the bias tee is GPIO port 1, pin 13, as libairspy's airspy_set_rf_bias", async () => {
  const { usb, calls } = fakeUsb((c) => (c.request === 25 ? (c.index === 0 ? u32(2) : u32(10e6, 2.5e6)) : [1]));
  const a = await Airspy.open(usb);
  calls.length = 0;
  await a.setRfBias(true);
  await a.setRfBias(false);
  assert.deepEqual(
    calls.map((c) => [c.dir, c.request, c.value, c.index, c.data?.length]),
    [["out", 21, 1, 45, 0], ["out", 21, 0, 45, 0]],
  );
});

test("Airspy: reads whole IQ blocks from the 16-bit stream", async () => {
  const { usb } = fakeUsb((c) => (c.request === 25 ? (c.index === 0 ? u32(2) : u32(6e6, 3e6)) : [1]), "AIRSPY MINI");
  const a = await Airspy.open(usb);
  assert.equal(a.model, "Airspy Mini");
  await a.start();
  const iq = await a.read(100_000);
  assert.equal(iq.length, 200_000);
  assert.ok(iq.every((v) => v === 0), "mid-scale words are silence");
});

test("HydraSDR RFOne: known by its USB id, its product or its firmware, and tuned with 8 bytes", async () => {
  for (const [vendorId, product, firmware] of [
    [0x38af, "HydraSDR RFOne", ""],
    [0x1d50, "HYDRASDR", ""],
    [0x1d50, "AIRSPY", "HydraSDR RFOne v1.0.0-rc2 2025-07-01"],
  ] as const) {
    const version = [...new TextEncoder().encode(`${firmware}\0\0`)];
    const { usb, calls } = fakeUsb((c) => {
      if (c.request === 10) return version;
      return c.request !== 25 ? [1] : c.index === 0 ? u32(3) : u32(10e6, 5e6, 2.5e6);
    }, product);
    Object.assign(usb, { vendorId });
    const a = await Airspy.open(usb);
    assert.deepEqual([a.model, a.firmware, a.sampleRates], ["HydraSDR RFOne", firmware, [10e6, 5e6, 2.5e6]]);
    calls.length = 0;
    await a.setSampleRate(5e6);
    await a.setFrequency(1700e6);
    assert.deepEqual(calls[0], { dir: "in", request: 12, value: 0, index: 1, length: 1 });
    assert.deepEqual(calls[1], { dir: "out", request: 13, value: 0, index: 0, data: u32(1_700_000_000, 0) });
    await assert.rejects(a.setSampleRate(6e6), /HydraSDR: no 6 MS\/s/);
  }
});

test("Airspy and HydraSDR: no centre below what the synthesiser can do at the rate", async () => {
  for (const [rate, lowest] of [[10e6, 22_656_250], [6e6, 24_656_250], [5e6, 25_156_250], [3e6, 26_156_250], [2.5e6, 26_406_250]]) {
    const { usb, calls } = fakeUsb((c) => (c.request === 25 ? (c.index === 0 ? u32(1) : u32(rate)) : [1]));
    const a = await Airspy.open(usb);
    await a.setSampleRate(rate);
    calls.length = 0;
    const asked = [20e6, lowest, lowest + 1];
    const got: number[] = [];
    for (const hz of asked) got.push(await a.setFrequency(hz));
    assert.deepEqual(got, [lowest, lowest, lowest + 1]);
    assert.deepEqual(calls.map((c) => c.data), [u32(lowest), u32(lowest), u32(lowest + 1)]);
  }
});

test("Airspy HF+: LO in kHz big-endian, centre corrected by the reported delta, attenuator from gain", async () => {
  const answers = (c: Call): number[] | DataView => {
    if (c.request === 3) return c.index === 0 ? u32(3) : u32(912e3, 768e3, 384e3);
    if (c.request === 14) return [0, 0, 1]; // only 384 kS/s is low-IF
    if (c.request === 19) return c.index === 0 ? u32(9) : [...new Uint8Array(Float32Array.from({ length: 9 }, (_, i) => 6 * i).buffer)];
    if (c.request === 15) return [6]; // filter gain: -6 dB → ×0.5
    if (c.request === 16) return [10, 0x18, 0xfc, 0xff]; // -1000 / 2^10 kHz
    return [0];
  };
  const { usb, calls } = fakeUsb(answers, "AIRSPY HF+ Discovery");
  const a = await AirspyHf.open(usb);
  assert.equal(a.model, "Airspy HF+ Discovery");
  assert.deepEqual(a.lowIf, [false, false, true]);
  assert.equal(a.sweepRate(), 384e3);
  calls.length = 0;
  await a.setSampleRate(912e3); // zero-IF: the LO goes to at least 180 kHz first
  assert.deepEqual(calls[0], { dir: "out", request: 2, value: 0, index: 0, data: [0, 0, 0, 180] });
  assert.deepEqual([calls[1].request, calls[1].index], [4, 0]);
  assert.equal(await a.tune(180e3), 180e3 + (1000 * 1e3) / 1024); // off by the delta there as anywhere
  calls.length = 0;
  const centre = await a.tune(7_100_400);
  assert.deepEqual(calls[0].data, [0, 0, 0x1b, 0xbc]); // 7100 kHz
  assert.equal(centre, 7_100_000 + (1000 * 1e3) / 1024);
  calls.length = 0;
  assert.equal(await a.tune(7_100_200), centre); // the same kHz: nothing sent
  assert.equal(calls.length, 0);
  await a.setGain(30); // 18 dB of attenuation is step 3
  assert.deepEqual(calls.map((c) => [c.request, c.value]), [[10, 0], [12, 3], [13, 1]]);
});
