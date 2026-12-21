// Runs the app's WebUSB drivers for Airspy R2 / Mini and Airspy HF+ against real hardware from Node, like
// hackrf-probe.ts: sweeps a range step by step the way airspy.worker.ts does and prints what the detector found.
// Broadcast FM (Airspy) or the shortwave broadcast bands (HF+) should come out on their own frequencies; a station
// mirrored around each step's centre would mean the spectrum is upside down.
//   cd app && node --experimental-strip-types tools/airspy-probe.ts [loMHz] [hiMHz] [sweeps] [gain dB | agc]
import { readFileSync } from "node:fs";

import { WebUSB } from "usb";

import { bandAt, formatFreq } from "../src/bands.ts";
import init, { Detector, RtlSweep } from "../src/dsp/pkg/sdretriever_dsp.js";
import type { DetectedSignal } from "../src/radio/protocol.ts";
import { AIRSPY_GAIN_STEPS, AIRSPY_USB_FILTERS, Airspy } from "../src/radio/airspy.ts";
import { AIRSPYHF_RANGE, AIRSPYHF_USB_FILTERS, AirspyHf } from "../src/radio/airspyhf.ts";

await init({ module_or_path: readFileSync(new URL("../src/dsp/pkg/sdretriever_dsp_bg.wasm", import.meta.url)) });

const usb = new WebUSB({ allowAllDevices: true });
const devices = await usb.getDevices();
const of = (filters: USBDeviceFilter[]) =>
  devices.find((d) => filters.some((f) => f.vendorId === d.vendorId && f.productId === d.productId));
const dev = of(AIRSPY_USB_FILTERS) ?? of(AIRSPYHF_USB_FILTERS);
if (!dev) {
  console.error("No Airspy found. Plugged in, not held by airspy_rx, SDR# , SDR++ or a browser tab?");
  process.exit(1);
}
const hf = of(AIRSPYHF_USB_FILTERS) === dev;

const gainArg = process.argv[5] ?? "30";
const gainDb = gainArg === "agc" ? null : Number(gainArg);
const [lo, hi] = [Number(process.argv[2] ?? (hf ? 3 : 87.5)) * 1e6, Number(process.argv[3] ?? (hf ? 30 : 108)) * 1e6];
const sweeps = Number(process.argv[4] ?? 5);

type Radio = { fs: number; settle: number; block: number; tune(hz: number): Promise<number>; read(n: number): Promise<Float32Array>; close(): Promise<void> };
let radio: Radio;
if (hf) {
  const a = await AirspyHf.open(dev);
  const fs = a.sweepRate();
  console.log(`${a.model}, firmware ${await a.firmware()}, serial ${a.serial}`);
  console.log(`rates ${a.sampleRates.map((r, i) => `${r / 1e3}k${a.lowIf[i] ? " (low IF)" : ""}`).join(", ")}; sweeping at ${fs / 1e3}k`);
  await a.setSampleRate(fs);
  await a.setGain(gainDb === null ? null : Math.min(48, gainDb));
  await a.start();
  radio = { fs, settle: 16_384, block: 32_768, tune: (hz) => a.tune(hz), read: (n) => a.read(n), close: () => a.close() };
} else {
  const a = await Airspy.open(dev);
  const fs = Math.max(...a.sampleRates);
  console.log(`${a.model}, firmware ${await a.firmware()}, serial ${a.serial}`);
  console.log(`rates ${a.sampleRates.map((r) => r / 1e6).join(", ")} MS/s; sweeping at ${fs / 1e6}`);
  await a.setSampleRate(fs);
  await a.setGain(gainDb === null ? null : Math.round((Math.min(50, gainDb) / 50) * (AIRSPY_GAIN_STEPS - 1)));
  await a.start();
  const tune = async (hz: number) => (await a.setFrequency(hz), Math.round(hz));
  radio = { fs, settle: 65_536, block: 65_536, tune, read: (n) => a.read(n), close: () => a.close() };
}

let fft = 256;
while (radio.fs / fft > (hf ? 5e3 : 10e3)) fft *= 2;
const sw = new RtlSweep(lo, hi, hf ? 10_000 : 100_000, fft);
const det = new Detector(sw.bins(), sw.start_hz(), sw.bin_hz(), 20);
const step = sw.usable() * radio.fs * 0.95;
const gap = hf ? AIRSPYHF_RANGE.gap : null;
const centres: number[] = [];
for (let f = lo + step / 2; f - step / 2 < hi; f += step) {
  if (!gap || f + step / 2 <= gap[0] || f - step / 2 >= gap[1]) centres.push(f);
}
const t0 = performance.now();
for (let s = 0; s < sweeps; s++) {
  const t = performance.now();
  for (const f of centres) {
    const c = await radio.tune(f);
    await radio.read(radio.settle);
    sw.push_f32(await radio.read(radio.block), c, radio.fs);
  }
  det.push(sw.take_row());
  console.log(`sweep ${s + 1}: ${centres.length} steps in ${((performance.now() - t) / 1000).toFixed(2)} s`);
}
console.log(`${sweeps} sweeps in ${((performance.now() - t0) / 1000).toFixed(1)} s`);

const a = det.analyze();
const signals = (a.signals() as DetectedSignal[]).filter((s) => !s.clock_spur);
console.log(`${signals.length} signals, strongest:`);
for (const s of signals.slice(0, 30)) {
  const width = s.freq_hi - s.freq_lo;
  console.log(
    `  ${formatFreq(s.freq).padStart(13)}  +${s.peak_db.toFixed(0).padStart(2)} dB  ${s.kind.padEnd(12)} ${(width / 1e3).toFixed(0).padStart(6)} kHz  ${bandAt(s.freq).label}`,
  );
}
await radio.close();
