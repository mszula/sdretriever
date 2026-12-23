// Runs the app's WebUSB HackRF driver against real hardware from Node, without Chrome's device chooser:
// the `usb` package exposes the same WebUSB API. Sweeps 1–6000 MHz like the app and prints what it found.
// With a CSV path it also writes the rows in hackrf_sweep's format, for `--example csv`.
//   cd app && node --experimental-strip-types tools/hackrf-probe.ts [seconds] [out.csv]
import { createWriteStream, readFileSync } from "node:fs";

import { WebUSB } from "usb";

import { bandAt, formatFreq } from "../src/bands.ts";
import init, { Detector, HackrfSweep, fft_size, sweep_range_mhz } from "../src/dsp/pkg/sdretriever_dsp.js";
import type { DetectedSignal } from "../src/radio/protocol.ts";
import { HACKRF_USB_FILTERS, HackRF, SWEEP } from "../src/radio/hackrf.ts";

const seconds = Number(process.argv[2] ?? 10);
const csv = process.argv[3] ? createWriteStream(process.argv[3]) : null;
await init({ module_or_path: readFileSync(new URL("../src/dsp/pkg/sdretriever_dsp_bg.wasm", import.meta.url)) });

const usb = new WebUSB({ allowAllDevices: true });
const dev = (await usb.getDevices()).find((d) =>
  HACKRF_USB_FILTERS.some((f) => f.vendorId === d.vendorId && f.productId === d.productId),
);
if (!dev) {
  console.error("No HackRF found. Plugged in, PortaPack in HackRF mode, not held by hackrf_*, SDR++ or a browser tab?");
  process.exit(1);
}

const h = await HackRF.open(dev);
console.log(`${(await h.board()).name}, firmware ${await h.firmware()}, USB API ${h.api.toString(16)}, serial ${h.serial}`);

const [lo, hi] = sweep_range_mhz(1, 6000, 20);
const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, 100_000), SWEEP.sampleRate);
const det = new Detector(asm.bins(), asm.start_hz(), asm.bin_hz(), 120);
let sweeps = 0;
const t0 = performance.now();
await h.startSweep([[lo, hi]], { lna: 32, vga: 20, amp: false }, (d) => {
  if (asm.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength)) === 0) return;
  const row = asm.take_row();
  if (row) {
    det.push(row);
    sweeps++;
    if (csv) writeCsv(row);
  }
});

/** One line per 5 MHz like hackrf_sweep: date, time, hz_low, hz_high, bin width, samples, dB... */
function writeCsv(row: Float32Array) {
  const w = asm.bin_hz();
  const per = Math.round(5e6 / w);
  const [date, time] = new Date().toISOString().replace("Z", "").split("T");
  for (let i = 0; i < row.length; i += per) {
    const lo = Math.round(asm.start_hz() + i * w);
    const vals = Array.from(row.subarray(i, i + per), (v) => v.toFixed(2)).join(", ");
    csv!.write(`${date}, ${time}, ${lo}, ${Math.round(lo + per * w)}, ${w.toFixed(2)}, 8192, ${vals}\n`);
  }
}
const failed = h.done().catch((e: unknown) => e);
await Promise.race([new Promise((r) => setTimeout(r, seconds * 1000)), failed]);
const bytes = h.bytes;
await h.stop();
const secs = (performance.now() - t0) / 1000;
console.log(`${sweeps} sweeps in ${secs.toFixed(1)} s (${(sweeps / secs).toFixed(2)}/s), ${(bytes / secs / 1e6).toFixed(1)} MB/s, ${asm.blocks()} blocks`);

const a = det.analyze();
const signals = (a.signals() as DetectedSignal[]).filter((s) => !s.clock_spur);
console.log(`${signals.length} signals (${a.sweeps()} sweeps analysed), strongest:`);
for (const s of signals.slice(0, 30)) {
  const width = s.freq_hi - s.freq_lo;
  console.log(
    `  ${formatFreq(s.freq).padStart(13)}  +${s.peak_db.toFixed(0).padStart(2)} dB  ${s.kind.padEnd(12)} ${(width / 1e3).toFixed(0).padStart(6)} kHz  ${bandAt(s.freq).label}`,
  );
}
await h.close();
csv?.end();
