// Owns the RTL-SDR. It has no hardware sweep, so we retune step by step and build rows in Rust/WASM.
import { RTL2832U } from "@jtarrio/webrtlsdr/rtlsdr/rtl2832u.js";
import type { RtlDevice } from "@jtarrio/webrtlsdr/rtlsdr/rtldevice.js";
import init, { RtlSweep } from "../dsp/pkg/eter_dsp.js";
import { scope } from "./scope.ts";
import { findDevice, type FromRadio, type ScanSettings, type ToRadio } from "./protocol.ts";

const SAMPLE_RATE = 2_400_000;
const FFT = 256;
const SETTLE_SAMPLES = 16_384; // read and dropped after each retune: still the old frequency
const STEP_SAMPLES = 32_768;
const PREVIEW_MS = 700;
// A step (retune and two reads) takes tens of milliseconds. WebUSB transfers have no timeout of their own, so a
// stick that stops streaming (pulled out, or taken over by another program) would keep the sweep waiting forever.
const STEP_TIMEOUT_MS = 3000;
const OPEN_TIMEOUT_MS = 6000; // init and tuner calibration, a few hundred transfers

const ready = init();
let rtl: RtlDevice | null = null;
let usb: USBDevice | null = null;
let range = { minHz: 24e6, maxHz: 1766e6 };
let run = 0; // bumping it stops the running sweep loop
// Sweeps take turns: a new one starts once the old one has let go of the device, so their USB transfers never
// interleave (two sweeps retuning at once leave the tuner in a mess).
let queue: Promise<void> = Promise.resolve();

class Stalled extends Error {
  constructor() {
    super("stopped responding");
  }
}

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

/** `p`, or a Stalled error once it has taken longer than `ms`. */
function deadline<T>(p: Promise<T>, ms = STEP_TIMEOUT_MS): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Stalled()), ms);
  });
  return Promise.race([p, late]).finally(() => clearTimeout(timer));
}

async function open(vendorId: number, productId: number, serial: string) {
  await ready;
  usb = await findDevice(vendorId, productId, serial);
  await deadline(usb.open());
  // a stick wedged by a transfer cut short (a page closed mid-sweep) stops answering even its first register write
  rtl = await deadline(RTL2832U.open(usb), OPEN_TIMEOUT_MS);
  // the Blog V4 has a built-in upconverter for HF; plain R820T/R828D sticks start around 24 MHz
  const v4 = usb.manufacturerName === "RTLSDRBlog" && usb.productName === "Blog V4";
  range = { minHz: v4 ? 0.5e6 : 24e6, maxHz: 1766e6 };
  const name = v4 ? "RTL-SDR Blog V4" : "RTL-SDR";
  post({ type: "opened", name, detail: usb.productName ?? "", ...range });
}

/** Closes and opens the stick again: closing ends the transfers it hung on. Fails if another program has it. */
async function reopen(): Promise<RtlDevice> {
  if (!usb) throw new Error("RTL-SDR is not open");
  const d = usb;
  rtl = null;
  await deadline(d.close()).catch(() => {});
  await deadline(d.open());
  rtl = await deadline(RTL2832U.open(d), OPEN_TIMEOUT_MS);
  return rtl;
}

async function setup(dev: RtlDevice, gain: number | null): Promise<number> {
  const fs = await dev.setSampleRate(SAMPLE_RATE);
  await dev.setGain(gain);
  await dev.resetBuffer();
  return fs;
}

async function step(dev: RtlDevice, f: number) {
  await dev.setCenterFrequency(f);
  await dev.readSamples(SETTLE_SAMPLES);
  return dev.readSamples(STEP_SAMPLES);
}

let pendingGain: number | null | undefined;
let gridKey = "";
let scanning = false;

async function scan(s: ScanSettings, id: number) {
  if (run !== id) return; // stopped or replaced while it waited its turn
  let dev = rtl ?? (await reopen()); // after a stall the stick may have been left closed
  const lo = Math.max(range.minHz, Math.floor(s.loMhz) * 1e6);
  const hi = Math.min(range.maxHz, Math.ceil(s.hiMhz) * 1e6);
  if (hi <= lo) throw new Error("the range is outside what RTL-SDR can receive");
  let gain = s.rtlGain;
  let fs = 0;
  // A stall reopens the stick and carries on; a second one in a row ends the sweep with an error.
  let stalled = false;
  const guarded = async <T>(op: (d: RtlDevice) => Promise<T>): Promise<T> => {
    for (;;) {
      try {
        const out = await deadline(op(dev));
        stalled = false;
        return out;
      } catch (err) {
        if (!(err instanceof Stalled) || stalled) throw err;
        stalled = true;
        dev = await reopen();
        fs = await deadline(setup(dev, gain));
      }
    }
  };
  fs = await guarded((d) => setup(d, gain));
  const sw = new RtlSweep(lo, hi, s.binHz, FFT);
  const stepHz = sw.usable() * fs * 0.95; // slight overlap between steps
  const centers: number[] = [];
  for (let f = lo + stepHz / 2; f - stepHz / 2 < hi; f += stepHz) centers.push(f);
  const key = `${lo}|${hi}|${s.binHz}`;
  if (key !== gridKey || !scanning) post({ type: "grid", grid: { startHz: sw.start_hz(), binHz: sw.bin_hz(), bins: sw.bins() } });
  gridKey = key;
  scanning = true;
  let sweep = 0;
  try {
    while (run === id) {
      const t0 = performance.now();
      let bytes = 0;
      let lastPreview = t0;
      for (let i = 0; i < centers.length && run === id; i++) {
        if (pendingGain !== undefined) {
          gain = pendingGain;
          pendingGain = undefined;
          await guarded((d) => d.setGain(gain));
        }
        const f = centers[i];
        const block = await guarded((d) => step(d, f));
        bytes += block.data.byteLength;
        sw.push(new Uint8Array(block.data), f, fs);
        const now = performance.now();
        if (now - lastPreview > PREVIEW_MS) {
          const row = sw.snapshot();
          post({ type: "row", row, partial: true, progress: (i + 1) / centers.length, sweep, sweepMs: now - t0, mbps: 0 }, [row.buffer]);
          lastPreview = now;
        }
      }
      if (run !== id) break;
      const row = sw.take_row();
      const ms = performance.now() - t0;
      post({ type: "row", row, partial: false, sweep: ++sweep, sweepMs: ms, mbps: bytes / ms / 1000 }, [row.buffer]);
    }
  } finally {
    sw.free();
  }
}

onmessage = async (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  try {
    if (m.type === "open") await open(m.vendorId, m.productId, m.serial);
    else if (m.type === "scan") {
      const id = ++run; // a scan already running ends at its next step, this one starts after it
      queue = queue.then(() => scan(m.settings, id)).catch((err) => post({ type: "error", message: `RTL-SDR: ${err?.message ?? err}` }));
    } else if (m.type === "gains") {
      pendingGain = m.rtlGain; // taken at the next step of the sweep
    } else if (m.type === "stop") {
      run++;
      scanning = false;
      post({ type: "stopped" });
    } else if (m.type === "close") {
      run++;
      await deadline(queue).catch(() => {});
      await rtl?.close().catch(() => {});
      rtl = null;
      usb = null;
      post({ type: "closed" });
    }
  } catch (err) {
    post({ type: "error", message: err instanceof Error ? err.message : String(err) });
  }
};
