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

const ready = init();
let rtl: RtlDevice | null = null;
let usb: USBDevice | null = null;
let range = { minHz: 24e6, maxHz: 1766e6 };
let run = 0; // bumping it stops the running sweep loop

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

async function open(vendorId: number, productId: number, serial: string) {
  await ready;
  usb = await findDevice(vendorId, productId, serial);
  await usb.open();
  rtl = await RTL2832U.open(usb);
  // the Blog V4 has a built-in upconverter for HF; plain R820T/R828D sticks start around 24 MHz
  const v4 = usb.manufacturerName === "RTLSDRBlog" && usb.productName === "Blog V4";
  range = { minHz: v4 ? 0.5e6 : 24e6, maxHz: 1766e6 };
  const name = v4 ? "RTL-SDR Blog V4" : "RTL-SDR";
  post({ type: "opened", name, detail: usb.productName ?? "", ...range });
}

let pendingGain: number | null | undefined;
let gridKey = "";
let scanning = false;

async function scan(s: ScanSettings) {
  if (!rtl) throw new Error("RTL-SDR is not open");
  const dev = rtl;
  const id = ++run;
  const lo = Math.max(range.minHz, Math.floor(s.loMhz) * 1e6);
  const hi = Math.min(range.maxHz, Math.ceil(s.hiMhz) * 1e6);
  if (hi <= lo) throw new Error("the range is outside what RTL-SDR can receive");
  const fs = await dev.setSampleRate(SAMPLE_RATE);
  await dev.setGain(s.rtlGain);
  await dev.resetBuffer();
  const sw = new RtlSweep(lo, hi, s.binHz, FFT);
  const step = sw.usable() * fs * 0.95; // slight overlap between steps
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
      for (let f = lo + step / 2; f - step / 2 < hi && run === id; f += step) {
        if (pendingGain !== undefined) {
          await dev.setGain(pendingGain);
          pendingGain = undefined;
        }
        await dev.setCenterFrequency(f);
        await dev.readSamples(SETTLE_SAMPLES);
        const block = await dev.readSamples(STEP_SAMPLES);
        bytes += block.data.byteLength;
        sw.push(new Uint8Array(block.data), f, fs);
        const now = performance.now();
        if (now - lastPreview > PREVIEW_MS) {
          const row = sw.snapshot();
          post({ type: "row", row, partial: true, sweep, sweepMs: now - t0, mbps: 0 }, [row.buffer]);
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
      run++; // a scan already running ends at its next step
      void scan(m.settings).catch((err) => post({ type: "error", message: `RTL-SDR: ${err?.message ?? err}` }));
    } else if (m.type === "gains") {
      pendingGain = m.rtlGain; // taken at the next step of the sweep
    } else if (m.type === "stop") {
      run++;
      scanning = false;
      post({ type: "stopped" });
    } else if (m.type === "close") {
      run++;
      await rtl?.close().catch(() => {});
      rtl = null;
      usb = null;
      post({ type: "closed" });
    }
  } catch (err) {
    post({ type: "error", message: err instanceof Error ? err.message : String(err) });
  }
};
