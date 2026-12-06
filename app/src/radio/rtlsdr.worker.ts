// Owns one RTL-SDR stick. It has no hardware sweep, so the sweep retunes step by step and builds rows in
// Rust/WASM. The stick does one thing at a time: a loop takes the next piece of work each round (a capture for
// recognition, listening, a decoder session, or one step of the sweep), so the sweep stops where it is for the
// others and carries on from the same step afterwards.
import { RTL2832U } from "@jtarrio/webrtlsdr/rtlsdr/rtl2832u.js";
import type { RtlDevice } from "@jtarrio/webrtlsdr/rtlsdr/rtldevice.js";
import init, { AdsbTracker, AprsListener, DmrListener, NarrowCapture, RtlSweep, SondeListener, Vdl2Listener } from "../dsp/pkg/eter_dsp.js";
import { IsmClient } from "./ism-client.ts";
import { ListenChain } from "./listen-chain.ts";
import { RdsClient } from "./rds-client.ts";
import { scope } from "./scope.ts";
import {
  findDevice,
  openRetrying,
  type Aircraft,
  type AprsHeard,
  type AprsStation,
  type DmrBurst,
  type DmrSummary,
  type FromRadio,
  type ListenSettings,
  type ScanSettings,
  type Sonde,
  type ToRadio,
  type Vdl2Summary,
} from "./protocol.ts";

const SWEEP_FS = 2_400_000;
const FFT = 256;
/** Row bins at most this wide. A weak FM station on a crowded band stands only a few dB over its neighbours'
 *  hump in a 25 kHz bin and drowns in a 100 kHz one (recorded 2026-12-06). The stick's FFT bins are ~9 kHz anyway,
 *  so finer rows cost nothing on the radio, only a larger detector. */
const MAX_BIN_HZ = 25_000;
const SETTLE_SAMPLES = 16_384; // dropped after each retune: still the old frequency
const STEP_SAMPLES = 32_768;
const PREVIEW_MS = 500;
// A step (retune and a read) takes tens of milliseconds. WebUSB transfers have no timeout of their own, so a
// stick that stops streaming (pulled out, or taken over by another program) would keep everything waiting forever.
const STEP_TIMEOUT_MS = 3000;
const OPEN_TIMEOUT_MS = 6000; // init and tuner calibration, a few hundred transfers
/** Captures and listening read the stick without gaps: several transfers queued, so its small FIFO never
 *  overflows between two of them. */
const TRANSFER_BYTES = 131_072;
const IN_FLIGHT = 4;
/** A narrow target sits this far off the middle of the band, away from the DC spike. */
const OFFSET_HZ = 300e3;
const LISTEN_FS = 2_280_000; // 5 × 456 kHz: integer decimation all the way down to audio, as on HackRF
const NARROW_FS = 2_000_000; // long narrow captures (VOR), decimated in WASM as they come
/** The highest rate the RTL2832U delivers without dropping samples. */
const MAX_FS = 2_560_000;
/** The decoders' rate (as on HackRF): Mode S at 2 MS/s like dump1090 on the same sticks, APRS, DMR, RS41 and
 *  VDL2 at their own rates decimated from it. */
const DECODER_FS = 2_000_000;
/** The device monitor's rate: ±1.08 MHz usable around where the stick tunes (see senseCenter). */
const SENSE_FS = 2_400_000;

type Capture = Extract<ToRadio, { type: "capture" }>;
type Listen = { freqHz: number; settings: ListenSettings; deemphasisUs: number };
/** A decoder that follows a stream: aircraft, devices, APRS, DMR, radiosondes, VDL2. One at a time, as on
 *  HackRF; a new one ends the one before. */
type Session = {
  kind: "track" | "sense" | "aprs" | "dmr" | "sonde" | "vdl2";
  /** Where the stick tunes, and how fast it samples. */
  centerHz: number;
  fs: number;
  /** Sets the decoder up and tells the UI the session is on. Only the first time: after a stall the stick is
   *  reopened and the same decoder carries on with what it heard. */
  begin(): void;
  push(cs8: Uint8Array): void;
  /** Every second: what it heard so far. */
  report(): void;
  /** Frees the decoder; `announce`: tells the UI it is off (not when a session of the same kind replaced it, which
   *  the UI already shows). */
  end(announce: boolean): void;
};
type Sweep = {
  /** The grid (range and bin width): a new one starts a new detector history. */
  key: string;
  /** Which steps are taken (a focus, skipped bands). */
  plan: string;
  asm: RtlSweep;
  centers: number[];
  /** Some steps are left out: their bins keep what was seen there before. */
  gaps: boolean;
  i: number;
  /** Time spent on the steps of this sweep, without the pauses for captures and listening. */
  busyMs: number;
  bytes: number;
  lastPreview: number;
  done: number;
  lastRow: Float32Array | null;
};

const ready = init();
let rtl: RtlDevice | null = null;
let usb: USBDevice | null = null;
let range = { minHz: 24e6, maxHz: 1766e6 };

// What is wanted, set by messages; the loop does it.
let scan: ScanSettings | null = null;
let hold = false;
const captures: Capture[] = [];
let listen: Listen | null = null;
let session: Session | null = null;
let gain: number | null = 30;

let sw: Sweep | null = null;
let gridPosted = false;
/** The sweep state goes once the loop is between two pieces of work (a step may be half way). */
let discard = false;
/** The stick is set up for the sweep (sample rate, gain); captures and listening change both. */
let sweepReady = false;
let sweepFs = SWEEP_FS;
let chain: ListenChain | null = null;
let rdsClient: RdsClient | null = null;
const rds = () => (rdsClient ??= new RdsClient());
let ismClient: IsmClient | null = null;
const ism = () => (ismClient ??= new IsmClient((m) => post({ type: "ismEvents", events: m.events, seconds: m.seconds })));

let wake: (() => void) | null = null;
let loop: Promise<void> = Promise.resolve();

class Stalled extends Error {
  constructor() {
    super("stopped responding");
  }
}

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

function poke() {
  const w = wake;
  wake = null;
  w?.();
}

/** `p`, or a Stalled error once it has taken longer than `ms`. */
function deadline<T>(p: Promise<T>, ms = STEP_TIMEOUT_MS): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Stalled()), ms);
  });
  return Promise.race([p, late]).finally(() => clearTimeout(timer));
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

async function open(vendorId: number, productId: number, serial: string, nth?: number) {
  await ready;
  const u = await findDevice(vendorId, productId, serial, nth);
  usb = u;
  const dev = await openRetrying(u, async () => {
    await deadline(u.open());
    // a stick wedged by a transfer cut short (a page closed mid-sweep) stops answering even its first register write
    return deadline(RTL2832U.open(u), OPEN_TIMEOUT_MS);
  });
  rtl = dev;
  skipUnchangedWrites(dev);
  // the Blog V4 has a built-in upconverter for HF; plain R820T/R828D sticks start around 24 MHz
  const v4 = u.manufacturerName === "RTLSDRBlog" && u.productName === "Blog V4";
  range = { minHz: v4 ? 0.5e6 : 24e6, maxHz: 1766e6 };
  const name = v4 ? "RTL-SDR Blog V4" : "RTL-SDR";
  post({ type: "opened", name, detail: u.productName ?? "", ...range });
  loop = work();
}

/** Closes and opens the stick again: closing ends the transfers it hung on. Fails if another program has it. */
async function reopen(): Promise<RtlDevice> {
  if (!usb) throw new Error("RTL-SDR is not open");
  const d = usb;
  rtl = null;
  sweepReady = false;
  await deadline(d.close()).catch(() => {});
  await deadline(d.open());
  rtl = await deadline(RTL2832U.open(d), OPEN_TIMEOUT_MS);
  skipUnchangedWrites(rtl);
  return rtl;
}

const device = async () => rtl ?? (await reopen());

/** The R820T/R828D driver writes all its mux registers on every retune, changed or not, each write a round trip
 *  through Chrome's USB service. A write that leaves a register as it is gets skipped. Safe because every write
 *  goes through the driver's own copy of the registers, which this compares against. */
function skipUnchangedWrites(dev: RtlDevice) {
  type Tuner = { shadowRegs?: Uint8Array; _writeRegMask?: (addr: number, value: number, mask: number) => Promise<void> };
  const tuner = (dev as unknown as { tuner?: Tuner }).tuner;
  const write = tuner?._writeRegMask;
  if (!tuner?.shadowRegs || typeof write !== "function") return;
  tuner._writeRegMask = (addr, value, mask) => {
    // the copy is replaced when the tuner starts again: read it now
    const cur = tuner.shadowRegs?.[addr - 5];
    if (cur !== undefined && ((cur & ~mask) | (value & mask)) === cur) return Promise.resolve();
    return write.call(tuner, addr, value, mask);
  };
}

/** The loop: one piece of work a round, captures first. */
async function work() {
  let stalls = 0;
  while (usb) {
    if (discard) {
      sw?.asm.free();
      sw = null;
      gridPosted = false;
      discard = false;
    }
    const capture = captures.shift();
    // the session it works on: one that ends with an error ends here, not one that replaced it meanwhile
    const s = session;
    // a sweep with nothing in reach (another page's bands) waits: the UI tells why, from the radio's range
    const job = capture ? "capture" : listen ? "listen" : s ? "session" : scan && !hold && sweepSpan(scan) ? "sweep" : null;
    if (!job) {
      await new Promise<void>((r) => (wake = r));
      continue;
    }
    try {
      if (capture) await runCapture(capture);
      else if (listen) await runListen(listen);
      else if (s) await runSession(s);
      else if (scan) await sweepStep(scan);
      stalls = 0;
    } catch (err) {
      // a stall or a failed transfer reopens the stick and tries the same work again; a second one in a row is
      // reported
      if ((err instanceof Stalled || usbFailed(err)) && stalls++ === 0 && usb) {
        if (capture) captures.unshift(capture);
        await reopen().catch(() => {});
        continue;
      }
      stalls = 0;
      const message = err instanceof Error ? err.message : String(err);
      if (capture) post({ type: "captureFailed", id: capture.id, message });
      else {
        if (job === "listen") {
          listen = null;
          post({ type: "listening", freqHz: null });
        } else if (job === "session") {
          if (s && session === s) {
            session = null;
            s.end(true);
          }
        } else {
          scan = null;
          discard = true;
        }
        post({ type: "error", message: `RTL-SDR: ${message}` });
      }
    }
  }
}

// ---------- sweep ----------

/** What of the scan's range the stick reaches, or null for nothing. */
function sweepSpan(s: ScanSettings): [number, number] | null {
  const lo = Math.max(range.minHz, Math.floor(s.loMhz) * 1e6);
  const hi = Math.min(range.maxHz, Math.ceil(s.hiMhz) * 1e6);
  return hi > lo ? [lo, hi] : null;
}

/** A transfer Chrome reports as failed (NetworkError, a bad status), not a programming error. */
const usbFailed = (err: unknown) =>
  (err instanceof Error && err.name === "NetworkError") || /transfer error|USB read failed/i.test(String(err));

async function sweepStep(s: ScanSettings) {
  const span = sweepSpan(s);
  if (!span) return;
  const [lo, hi] = span;
  const dev = await device();
  if (!sweepReady) {
    sweepFs = await deadline(dev.setSampleRate(SWEEP_FS));
    await deadline(dev.setGain(gain));
    await deadline(dev.resetBuffer());
    sweepReady = true;
  }
  const binHz = Math.min(s.binHz, MAX_BIN_HZ);
  const key = `${lo}|${hi}|${binHz}`;
  if (!sw || sw.key !== key) {
    sw?.asm.free();
    const asm = new RtlSweep(lo, hi, binHz, FFT);
    sw = { key, plan: "", asm, centers: [], gaps: false, i: 0, busyMs: 0, bytes: 0, lastPreview: 0, done: 0, lastRow: null };
    gridPosted = false;
  }
  const w = sw;
  const plan = JSON.stringify([s.focusMhz ?? [], s.skipMhz ?? []]);
  if (w.plan !== plan) {
    // other steps: this sweep starts over
    const steps = stepPlan(lo, hi, w.asm.usable() * sweepFs * 0.95, s.focusMhz ?? [], s.skipMhz ?? []);
    Object.assign(w, { plan, centers: steps.centers, gaps: steps.gaps, i: 0, busyMs: 0, bytes: 0 });
    w.asm.take_row();
  }
  if (!gridPosted) {
    post({ type: "grid", grid: { startHz: w.asm.start_hz(), binHz: w.asm.bin_hz(), bins: w.asm.bins() } });
    gridPosted = true;
  }
  const t0 = performance.now();
  const f = w.centers[w.i];
  await deadline(dev.setCenterFrequency(f));
  // one read: the first part is still the old frequency
  const block = await deadline(dev.readSamples(SETTLE_SAMPLES + STEP_SAMPLES));
  if (w !== sw || discard) return;
  const data = new Uint8Array(block.data);
  if (data.length <= SETTLE_SAMPLES * 2) return; // a short read: the same step again
  w.asm.push(data.subarray(SETTLE_SAMPLES * 2), f, sweepFs);
  w.bytes += data.length - SETTLE_SAMPLES * 2;
  w.i++;
  const now = performance.now();
  w.busyMs += now - t0;
  if (w.i >= w.centers.length) {
    const row = w.asm.take_row();
    if (w.gaps) w.lastRow = fillGaps(row, w.lastRow);
    post({ type: "row", row, partial: false, sweep: ++w.done, sweepMs: w.busyMs, mbps: w.bytes / w.busyMs / 1000 }, [row.buffer]);
    w.i = 0;
    w.busyMs = 0;
    w.bytes = 0;
    w.lastPreview = now;
  } else if (now - w.lastPreview > PREVIEW_MS) {
    const row = w.asm.snapshot();
    post({ type: "row", row, partial: true, progress: w.i / w.centers.length, atHz: f, sweep: w.done, sweepMs: w.busyMs, mbps: 0 }, [row.buffer]);
    w.lastPreview = now;
  }
}

/** Step centres over lo..hi, leaving out steps that touch none of the focus bands or lie wholly in a skipped one. */
function stepPlan(lo: number, hi: number, stepHz: number, focus: [number, number][], skip: [number, number][]) {
  const all: number[] = [];
  for (let f = lo + stepHz / 2; f - stepHz / 2 < hi; f += stepHz) all.push(f);
  const touches = (f: number, [a, b]: [number, number]) => f - stepHz / 2 < b * 1e6 && f + stepHz / 2 > a * 1e6;
  const inside = (f: number, [a, b]: [number, number]) => f - stepHz / 2 >= a * 1e6 && f + stepHz / 2 <= b * 1e6;
  const kept = all.filter((f) => (!focus.length || focus.some((r) => touches(f, r))) && !skip.some((r) => inside(f, r)));
  return kept.length ? { centers: kept, gaps: kept.length < all.length } : { centers: all, gaps: false };
}

/** Bins of left-out steps keep the last spectrum seen there (or the row's median before any): the detector needs
 *  whole rows. Returns a copy for next time. */
function fillGaps(row: Float32Array, last: Float32Array | null): Float32Array {
  const finite = row.filter((v) => !Number.isNaN(v)).sort();
  const median = finite.length ? finite[finite.length >> 1] : 0;
  for (let i = 0; i < row.length; i++) {
    if (Number.isNaN(row[i])) row[i] = last && last.length === row.length && !Number.isNaN(last[i]) ? last[i] : median;
  }
  return row.slice();
}

// ---------- streaming: captures and listening ----------

/** Reads the stick without gaps until `onData` returns false. */
async function stream(onData: (b: Uint8Array) => boolean): Promise<void> {
  const u = usb;
  if (!u || !rtl) throw new Error("RTL-SDR is not open");
  await deadline(rtl.resetBuffer());
  let on = true;
  let last = performance.now();
  const one = async () => {
    while (on) {
      const r = await u.transferIn(1, TRANSFER_BYTES);
      if (!on) return;
      if (r.status === "stall") {
        await u.clearHalt("in", 1);
        continue;
      }
      if (r.status !== "ok" || !r.data) throw new Error(`USB read failed (${r.status})`);
      last = performance.now();
      if (!onData(new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength))) on = false;
    }
  };
  const loops = Array.from({ length: IN_FLIGHT }, one);
  let timer: ReturnType<typeof setInterval> | undefined;
  const watch = new Promise<never>((_, reject) => {
    timer = setInterval(() => {
      if (performance.now() - last > STEP_TIMEOUT_MS) reject(new Stalled());
    }, 500);
  });
  try {
    await Promise.race([Promise.all(loops), watch]);
  } finally {
    on = false;
    clearInterval(timer);
    // the transfers still queued come back within a few tens of milliseconds: the stick keeps streaming
    await Promise.race([Promise.allSettled(loops), sleep(1000)]);
  }
}

/** Exactly `bytes` of IQ from where the stick is tuned. */
async function receive(bytes: number): Promise<Uint8Array> {
  const out = new Uint8Array(bytes);
  let filled = 0;
  await stream((b) => {
    const n = Math.min(b.length, bytes - filled);
    out.set(b.subarray(0, n), filled);
    filled += n;
    return filled < bytes;
  });
  return out;
}

/** u8 centred on 127.5 (the RTL2832U's format) to int8 (HackRF's, which the decoders take), in place. */
function toCs8(b: Uint8Array) {
  const words = b.byteOffset % 4 === 0 ? b.length >> 2 : 0;
  if (words) {
    const w = new Uint32Array(b.buffer, b.byteOffset, words);
    for (let i = 0; i < words; i++) w[i] ^= 0x80808080;
  }
  for (let i = words * 4; i < b.length; i++) b[i] ^= 0x80;
}

function level(iq: Uint8Array): { rms: number; clip: number } {
  let sum = 0;
  let clip = 0;
  for (let i = 0; i < iq.length; i++) {
    const v = iq[i] - 127.5;
    sum += v * v;
    if (iq[i] === 0 || iq[i] === 255) clip++;
  }
  const n = Math.max(1, iq.length);
  return { rms: Math.sqrt(sum / n), clip: clip / n };
}

async function runCapture(c: Capture) {
  const dev = await device();
  sweepReady = false;
  if (c.narrow) return narrowCapture(dev, c);
  if (c.sampleRate > MAX_FS) throw new Error(`${c.sampleRate / 1e6} MS/s is more than RTL-SDR delivers`);
  await deadline(dev.setSampleRate(c.sampleRate));
  await deadline(dev.setCenterFrequency(c.centerHz));
  const settle = Math.round(c.sampleRate * 0.01) * 2; // the first 10 ms after tuning are unsettled
  const bytes = Math.round(c.sampleRate * c.seconds) * 2;
  let g = gain;
  for (let tries = 0; ; tries++) {
    await deadline(dev.setGain(g));
    const body = (await receive(settle + bytes)).slice(settle);
    const { rms, clip } = level(body);
    // clipped: once more with less gain, by how much it clipped (AGC sets its own)
    if (clip > 0.005 && tries < 2 && g !== null && g > 0) {
      g = Math.max(0, g - (clip > 0.05 ? 20 : 10));
      continue;
    }
    toCs8(body);
    post({ type: "capture", id: c.id, cs8: body.buffer, sampleRate: c.sampleRate, centerHz: c.centerHz, vga: g ?? -1, rms }, [body.buffer]);
    return;
  }
}

/** A long capture of a narrow band, moved to zero and decimated in WASM as it comes. */
async function narrowCapture(dev: RtlDevice, c: Capture) {
  await deadline(dev.setSampleRate(NARROW_FS));
  await deadline(dev.setGain(gain));
  await deadline(dev.setCenterFrequency(c.centerHz - OFFSET_HZ));
  const nc = new NarrowCapture(NARROW_FS, OFFSET_HZ, Math.round(NARROW_FS / c.sampleRate));
  try {
    const want = Math.round(c.sampleRate * c.seconds);
    let skip = Math.round(NARROW_FS * 0.01) * 2;
    await stream((b) => {
      if (skip > 0) {
        const k = Math.min(skip, b.length);
        b = b.subarray(k);
        skip -= k;
      }
      toCs8(b);
      nc.push(b);
      return nc.samples() < want;
    });
    const cs8 = nc.finish();
    const buf = cs8.buffer as ArrayBuffer;
    post({ type: "capture", id: c.id, cs8: buf, sampleRate: c.sampleRate, centerHz: c.centerHz, vga: gain ?? -1, rms: 0 }, [buf]);
  } finally {
    nc.free();
  }
}

async function runListen(req: Listen) {
  const dev = await device();
  sweepReady = false;
  const center = req.freqHz - OFFSET_HZ;
  await deadline(dev.setSampleRate(LISTEN_FS));
  await deadline(dev.setGain(gain));
  await deadline(dev.setCenterFrequency(center));
  const c = new ListenChain(LISTEN_FS, center, req.freqHz, req.settings, req.deemphasisUs, rds, post);
  chain = c;
  post({ type: "listening", freqHz: req.freqHz });
  try {
    await stream((b) => {
      if (listen !== req || !usb) return false;
      toCs8(b);
      c.push(b);
      return true;
    });
  } finally {
    chain = null;
    c.free();
    // stopped, not replaced by another channel
    if (!listen) post({ type: "listening", freqHz: null });
  }
}

/** The scan's gain, lowered when it clips here (a strong transmitter nearby): the decoders need the headroom more
 *  than the last few dB. */
async function decoderGain(dev: RtlDevice, fs: number) {
  let g = gain;
  for (let tries = 0; ; tries++) {
    await deadline(dev.setGain(g));
    if (g === null || g <= 0 || tries === 2) return;
    const settle = Math.round(fs * 0.01) * 2;
    const { clip } = level((await receive(settle + Math.round(fs * 0.05) * 2)).subarray(settle));
    if (clip <= 0.005) return;
    g = Math.max(0, g - (clip > 0.05 ? 20 : 10));
  }
}

/** The stick tuned for `s`, its samples to the decoder until a stop or another session replaces it. */
async function runSession(s: Session) {
  try {
    const dev = await device();
    sweepReady = false;
    await deadline(dev.setSampleRate(s.fs));
    await deadline(dev.setCenterFrequency(s.centerHz));
    await decoderGain(dev, s.fs);
    if (session !== s) return;
    s.begin();
    let last = performance.now();
    await stream((b) => {
      if (session !== s || !usb) return false;
      toCs8(b);
      s.push(b);
      const now = performance.now();
      if (now - last >= 1000) {
        last = now;
        s.report();
      }
      return true;
    });
  } finally {
    // stopped or replaced; a stall leaves it on, for the loop to try again after reopening the stick
    if (session !== s) s.end(session?.kind !== s.kind);
  }
}

/** Aircraft on 1090 MHz (ADS-B). */
function trackSession(freqHz: number): Session {
  let t: AdsbTracker | null = null;
  return {
    kind: "track",
    centerHz: freqHz,
    fs: DECODER_FS,
    begin() {
      if (t) return;
      t = new AdsbTracker();
      post({ type: "tracking", freqHz });
    },
    push: (b) => t?.push(b),
    report() {
      if (t) post({ type: "aircraft", aircraft: t.aircraft(60) as Aircraft[], frames: t.frames(), seconds: t.seconds() });
    },
    end(announce) {
      t?.free();
      t = null;
      if (announce) post({ type: "tracking", freqHz: null });
    },
  };
}

/** Where the stick tunes to monitor `freqHz`: 300 kHz below it, off the DC spike. On Europe's 868 MHz band higher
 *  up instead, so the window (867.8–869.9 MHz) holds both LoRaWAN's 868.1–868.5 MHz and Meshtastic's 869.525 MHz,
 *  which HackRF's 4 MS/s around 868.0 MHz reaches too. */
const senseCenter = (freqHz: number) => (freqHz >= 863e6 && freqHz <= 870e6 ? 868.85e6 : freqHz - OFFSET_HZ);

/** Sensors, remotes and LoRa nodes around `freqHz` (433/868 MHz…): rtl_433 and the LoRa decoder in their own
 *  worker, which reports as it decodes. */
function senseSession(freqHz: number): Session {
  const centerHz = senseCenter(freqHz);
  let on = false;
  return {
    kind: "sense",
    centerHz,
    fs: SENSE_FS,
    begin() {
      if (on) return;
      on = true;
      ism().start(SENSE_FS, freqHz - centerHz, freqHz);
      post({ type: "sensing", freqHz });
    },
    push: (b) => ism().push(b),
    report() {},
    end(announce) {
      // another frequency starts the decoder over by itself
      if (!announce) return;
      ismClient?.stop();
      post({ type: "sensing", freqHz: null });
    },
  };
}

/** APRS packets (144.800 MHz in Europe). */
function aprsSession(freqHz: number): Session {
  let a: AprsListener | null = null;
  return {
    kind: "aprs",
    centerHz: freqHz - OFFSET_HZ,
    fs: DECODER_FS,
    begin() {
      if (a) return;
      a = new AprsListener(DECODER_FS, OFFSET_HZ);
      post({ type: "aprsListening", freqHz });
    },
    push: (b) => a?.push(b),
    report() {
      if (a) post({ type: "aprs", stations: a.stations(86_400) as AprsStation[], log: a.log() as AprsHeard[], packets: a.packets(), seconds: a.seconds() });
    },
    end(announce) {
      a?.free();
      a = null;
      if (announce) post({ type: "aprsListening", freqHz: null });
    },
  };
}

/** DMR bursts on one channel. */
function dmrSession(freqHz: number): Session {
  let d: DmrListener | null = null;
  return {
    kind: "dmr",
    centerHz: freqHz - OFFSET_HZ,
    fs: DECODER_FS,
    begin() {
      if (d) return;
      d = new DmrListener(DECODER_FS, OFFSET_HZ);
      post({ type: "dmrListening", freqHz });
    },
    push: (b) => d?.push(b),
    report() {
      if (d) post({ type: "dmr", summary: d.summary() as DmrSummary, recent: d.recent() as DmrBurst[], seconds: d.seconds() });
    },
    end(announce) {
      d?.free();
      d = null;
      if (announce) post({ type: "dmrListening", freqHz: null });
    },
  };
}

/** RS41 radiosondes (400–406 MHz). */
function sondeSession(freqHz: number): Session {
  let so: SondeListener | null = null;
  return {
    kind: "sonde",
    centerHz: freqHz - OFFSET_HZ,
    fs: DECODER_FS,
    begin() {
      if (so) return;
      so = new SondeListener(DECODER_FS, OFFSET_HZ);
      post({ type: "sondeListening", freqHz });
    },
    push: (b) => so?.push(b),
    report() {
      if (so) post({ type: "sondes", sondes: so.sondes() as Sonde[], frames: so.frames(), seconds: so.seconds() });
    },
    end(announce) {
      so?.free();
      so = null;
      if (announce) post({ type: "sondeListening", freqHz: null });
    },
  };
}

/** VDL2 on the region's channels (136.65–136.975 MHz in Europe), all in one stream tuned 200 kHz below the
 *  lowest, as on HackRF. */
function vdl2Session(channels: number[]): Session {
  const centerHz = Math.min(...channels) - 200e3;
  let v: Vdl2Listener | null = null;
  return {
    kind: "vdl2",
    centerHz,
    fs: DECODER_FS,
    begin() {
      if (v) return;
      v = new Vdl2Listener(DECODER_FS, Float64Array.from(channels, (c) => c - centerHz));
      post({ type: "vdl2Listening", on: true });
    },
    push: (b) => v?.push(b),
    report() {
      if (v) post({ type: "vdl2", summary: v.summary() as Vdl2Summary, seconds: v.seconds() });
    },
    end(announce) {
      v?.free();
      v = null;
      if (announce) post({ type: "vdl2Listening", on: false });
    },
  };
}

/** The session a message asks for, if it asks for one. */
function sessionFor(m: ToRadio): Session | null {
  switch (m.type) {
    case "track":
      return trackSession(m.freqHz);
    case "sense":
      return senseSession(m.freqHz);
    case "aprs":
      return aprsSession(m.freqHz);
    case "dmr":
      return dmrSession(m.freqHz);
    case "sonde":
      return sondeSession(m.freqHz);
    case "vdl2":
      return vdl2Session(m.channels);
    default:
      return null;
  }
}

/** The session kind a stop message ends. */
const STOPS: Partial<Record<ToRadio["type"], Session["kind"]>> = {
  stopTrack: "track",
  stopSense: "sense",
  stopAprs: "aprs",
  stopDmr: "dmr",
  stopSonde: "sonde",
  stopVdl2: "vdl2",
};

onmessage = async (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  try {
    if (m.type === "open") await open(m.vendorId, m.productId, m.serial, m.nth);
    else if (m.type === "scan") {
      scan = m.settings;
      gain = m.settings.rtlGain;
      sweepReady = false;
      poke();
    } else if (m.type === "gains") {
      gain = m.rtlGain;
      sweepReady = false; // taken at the next step of the sweep
    } else if (m.type === "hold") {
      hold = m.on;
      poke();
    } else if (m.type === "capture") {
      captures.push(m);
      poke();
    } else if (m.type === "listen") {
      // within the band already streaming: only the demodulator changes
      if (listen && chain?.retune(m.freqHz, m.settings)) {
        listen.freqHz = m.freqHz;
        listen.settings = m.settings;
        post({ type: "listening", freqHz: m.freqHz });
      } else {
        // one session at a time, as on HackRF: a new one ends the others
        session = null;
        listen = { freqHz: m.freqHz, settings: m.settings, deemphasisUs: m.deemphasisUs };
        poke();
      }
    } else if (m.type === "stopListen") {
      listen = null;
      poke();
    } else if (sessionFor(m)) {
      listen = null;
      session = sessionFor(m);
      poke();
    } else if (STOPS[m.type]) {
      // only the kind it names: a stop that crossed a newer session of another kind leaves that one on
      if (session?.kind === STOPS[m.type]) {
        session = null;
        poke();
      }
    } else if (m.type === "stop") {
      scan = null;
      hold = false;
      listen = null;
      session = null;
      captures.length = 0;
      discard = true;
      poke();
      post({ type: "stopped" });
    } else if (m.type === "close") {
      scan = null;
      listen = null;
      session = null;
      captures.length = 0;
      const u = usb;
      usb = null;
      poke();
      await Promise.race([loop, sleep(2000)]);
      await rtl?.close().catch(() => {});
      if (!rtl) await u?.close().catch(() => {});
      rtl = null;
      post({ type: "closed" });
    }
  } catch (err) {
    post({ type: "error", message: err instanceof Error ? err.message : String(err) });
  }
};
