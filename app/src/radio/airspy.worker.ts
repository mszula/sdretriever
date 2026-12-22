// Owns an Airspy R2 / Mini or an Airspy HF+. Like the RTL-SDR they have no hardware sweep: we retune step by step
// and build rows in Rust/WASM, from float samples (both radios have more than the RTL-SDR's 8 bits).
import init, { RtlSweep } from "../dsp/pkg/sdretriever_dsp.js";
import { AIRSPY_GAIN_STEPS, AIRSPY_USB_FILTERS, Airspy } from "./airspy.ts";
import { AIRSPYHF_RANGE, AirspyHf } from "./airspyhf.ts";
import { scope } from "./scope.ts";
import { findDevice, openRetrying, type FromRadio, type ScanSettings, type ToRadio } from "./protocol.ts";

const PREVIEW_MS = 700;
const STEP_TIMEOUT_MS = 3000; // WebUSB transfers have no timeout of their own (see rtlsdr.worker.ts)

/** What the sweep needs from either radio. */
type Tuner = {
  name: string;
  detail: string;
  minHz: number;
  maxHz: number;
  /** A stretch it cannot tune to (the HF+ between its HF and VHF inputs), Hz. */
  gap: [number, number] | null;
  fs: number;
  fft: number;
  /** IQ samples read and dropped after a retune (old frequency, PLL settling), and read for the spectrum. */
  settle: number;
  block: number;
  start(gain: number | null): Promise<void>;
  setGain(gain: number | null): Promise<void>;
  /** Tunes near `hz`, returns the centre the samples really have. */
  tune(hz: number): Promise<number>;
  read(n: number): Promise<Float32Array>;
  close(): Promise<void>;
};

/** Smallest power of two with fine bins of at most `hz` (and at least 256 points, like the RTL-SDR). */
function fftFor(fs: number, hz: number): number {
  let n = 256;
  while (fs / n > hz) n *= 2;
  return n;
}

/** The app keeps one tuner gain for the software-swept radios: dB as on an RTL-SDR (0–50), or null for AGC. */
function airspyStep(db: number | null): number | null {
  return db === null ? null : Math.round((Math.max(0, Math.min(50, db)) / 50) * (AIRSPY_GAIN_STEPS - 1));
}

async function airspyTuner(usb: USBDevice): Promise<Tuner> {
  const a = await Airspy.open(usb);
  const fs = Math.max(...a.sampleRates);
  return {
    name: a.model,
    detail: await a.firmware().catch(() => ""),
    minHz: 24e6,
    maxHz: 1800e6,
    gap: null,
    fs,
    fft: fftFor(fs, 10e3),
    settle: 65_536,
    block: 65_536,
    async start(gain) {
      await a.setSampleRate(fs);
      await a.setGain(airspyStep(gain));
      await a.start();
    },
    setGain: (gain) => a.setGain(airspyStep(gain)),
    async tune(hz) {
      await a.setFrequency(hz);
      return Math.round(hz);
    },
    read: (n) => a.read(n),
    close: () => a.close(),
  };
}

async function airspyHfTuner(usb: USBDevice): Promise<Tuner> {
  const a = await AirspyHf.open(usb);
  const fs = a.sweepRate();
  const db = (g: number | null) => (g === null ? null : Math.max(0, Math.min(48, g)));
  return {
    name: a.model,
    detail: await a.firmware().catch(() => ""),
    minHz: AIRSPYHF_RANGE.minHz,
    maxHz: AIRSPYHF_RANGE.maxHz,
    gap: AIRSPYHF_RANGE.gap,
    fs,
    fft: fftFor(fs, 5e3),
    settle: 16_384,
    block: 32_768,
    async start(gain) {
      await a.setSampleRate(fs);
      await a.setGain(db(gain));
      await a.start();
    },
    setGain: (gain) => a.setGain(db(gain)),
    tune: (hz) => a.tune(hz),
    read: (n) => a.read(n),
    close: () => a.close(),
  };
}

class Stalled extends Error {
  constructor() {
    super("stopped responding");
  }
}

function deadline<T>(p: Promise<T>, ms = STEP_TIMEOUT_MS): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Stalled()), ms);
  });
  return Promise.race([p, late]).finally(() => clearTimeout(timer));
}

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

const ready = init();
let tuner: Tuner | null = null;
let usb: USBDevice | null = null;
let run = 0; // bumping it stops the running sweep loop
let queue: Promise<void> = Promise.resolve(); // sweeps take turns, as on the RTL-SDR
let pendingGain: number | null | undefined;
let gridKey = "";
let scanning = false;

const isAirspy = (d: USBDevice) => AIRSPY_USB_FILTERS.some((f) => f.vendorId === d.vendorId && f.productId === d.productId);

async function open(vendorId: number, productId: number, serial: string, nth?: number) {
  await ready;
  const u = await findDevice(vendorId, productId, serial, nth);
  usb = u;
  tuner = await openRetrying(u, async () => {
    await deadline(u.open());
    return deadline(isAirspy(u) ? airspyTuner(u) : airspyHfTuner(u), 6000);
  });
  post({ type: "opened", name: tuner.name, detail: tuner.detail, minHz: tuner.minHz, maxHz: tuner.maxHz });
}

/** Closes and opens the radio again: closing ends the transfers it hung on. */
async function reopen(): Promise<Tuner> {
  if (!usb) throw new Error("the radio is not open");
  const d = usb;
  await tuner?.close().catch(() => {});
  tuner = null;
  await deadline(d.open());
  tuner = await deadline(isAirspy(d) ? airspyTuner(d) : airspyHfTuner(d), 6000);
  return tuner;
}

/** Step centres covering lo–hi, leaving out the gap (a step must not straddle it either). */
function centres(t: Tuner, lo: number, hi: number, stepHz: number): number[] {
  const parts: [number, number][] = t.gap
    ? [[lo, Math.min(hi, t.gap[0])], [Math.max(lo, t.gap[1]), hi]]
    : [[lo, hi]];
  const out: number[] = [];
  for (const [a, b] of parts) {
    if (b <= a) continue;
    for (let f = a + stepHz / 2; f - stepHz / 2 < b; f += stepHz) {
      out.push(t.gap && f < t.gap[0] ? Math.min(f, t.gap[0] - stepHz / 2) : f);
    }
  }
  return out;
}

/** A sweep that keeps failing is tried again after these pauses, with the radio reopened, before it gives up (as on
 *  RTL-SDR): a radio that a hub or the computer's power saving cut off for a while comes back. */
const SWEEP_RETRY_S = [2, 5, 15, 30, 60];

async function scanRetrying(s: ScanSettings, id: number, name: string) {
  for (let i = 0; ; i++) {
    try {
      return await scan(s, id);
    } catch (err) {
      if (run !== id || !usb || i >= SWEEP_RETRY_S.length) throw err;
      post({ type: "error", message: `${name}: ${err instanceof Error ? err.message : String(err)}` });
      // a stop or another scan ends the wait
      const until = Date.now() + SWEEP_RETRY_S[i] * 1000;
      while (run === id && Date.now() < until) await new Promise((r) => setTimeout(r, 250));
      if (run !== id) return;
      await reopen().catch(() => {});
    }
  }
}

async function scan(s: ScanSettings, id: number) {
  if (run !== id) return;
  let t = tuner ?? (await reopen());
  const lo = Math.max(t.minHz, Math.floor(s.loMhz) * 1e6);
  const hi = Math.min(t.maxHz, Math.ceil(s.hiMhz) * 1e6);
  // nothing of it within reach (a page's bands on the other end of the spectrum): idle, and the UI says why
  if (hi <= lo) return;
  let gain = s.rtlGain;
  let stalled = false;
  const guarded = async <T>(op: (t: Tuner) => Promise<T>): Promise<T> => {
    for (;;) {
      try {
        const out = await deadline(op(t));
        stalled = false;
        return out;
      } catch (err) {
        if (!(err instanceof Stalled) || stalled) throw err;
        stalled = true;
        t = await reopen();
        await deadline(t.start(gain));
      }
    }
  };
  await guarded((t) => t.start(gain));
  const sw = new RtlSweep(lo, hi, s.binHz, t.fft);
  const steps = centres(t, lo, hi, sw.usable() * t.fs * 0.95);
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
      for (let i = 0; i < steps.length && run === id; i++) {
        if (pendingGain !== undefined) {
          gain = pendingGain;
          pendingGain = undefined;
          await guarded((t) => t.setGain(gain));
        }
        const [centre, iq] = await guarded(async (t) => {
          const c = await t.tune(steps[i]);
          await t.read(t.settle);
          return [c, await t.read(t.block)] as const;
        });
        bytes += iq.byteLength / 2; // what came over USB: 16 bits a real sample (Airspy) or an I or Q (HF+)
        sw.push_f32(iq, centre, t.fs);
        const now = performance.now();
        if (now - lastPreview > PREVIEW_MS) {
          const row = sw.snapshot();
          post({ type: "row", row, partial: true, progress: (i + 1) / steps.length, atHz: steps[i], sweep, sweepMs: now - t0, mbps: 0 }, [row.buffer]);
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
  const name = tuner?.name ?? "Airspy";
  try {
    if (m.type === "open") await open(m.vendorId, m.productId, m.serial, m.nth);
    else if (m.type === "scan") {
      const id = ++run;
      queue = queue.then(() => scanRetrying(m.settings, id, name)).catch((err) => post({ type: "error", message: `${name}: ${err?.message ?? err}` }));
    } else if (m.type === "gains") {
      pendingGain = m.rtlGain;
    } else if (m.type === "stop") {
      run++;
      scanning = false;
      post({ type: "stopped" });
    } else if (m.type === "close") {
      run++;
      await deadline(queue).catch(() => {});
      await tuner?.close().catch(() => {});
      tuner = null;
      usb = null;
      post({ type: "closed" });
    }
  } catch (err) {
    post({ type: "error", message: `${name}: ${err instanceof Error ? err.message : String(err)}` });
  }
};
