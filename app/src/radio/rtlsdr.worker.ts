// Owns one RTL-SDR stick. It has no hardware sweep, so the sweep retunes step by step and builds rows in
// Rust/WASM. The stick does one thing at a time: a loop takes the next piece of work each round (a capture for
// recognition, listening, a decoder session, or one step of the sweep), so the sweep stops where it is for the
// others and carries on from the same step afterwards.
import { RTL2832U } from "@jtarrio/webrtlsdr/rtlsdr/rtl2832u.js";
import type { RtlDevice } from "@jtarrio/webrtlsdr/rtlsdr/rtldevice.js";
import init, { AcarsListener, AdsbTracker, AisListener, AprsListener, DmrListener, NarrowCapture, PulseCapture, RtlSweep, SondeListener, Vdl2Listener, VoiceListener } from "../dsp/pkg/sdretriever_dsp.js";
import { DabChain } from "./dab-chain.ts";
import { IsmClient } from "./ism-client.ts";
import { ListenChain } from "./listen-chain.ts";
import { LiveSpectrum } from "./live.ts";
import { RdsClient } from "./rds-client.ts";
import { scope } from "./scope.ts";
import {
  findDevice,
  openRetrying,
  type AcarsSummary,
  type AisSummary,
  type Aircraft,
  type AprsHeard,
  type AprsStation,
  type DmrBurst,
  type DmrSummary,
  type VoiceReport,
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
const DAB_FS = 2_048_000; // DAB's own rate: 2048 samples a symbol
const NARROW_FS = 2_000_000; // long narrow captures (VOR), decimated in WASM as they come
/** The highest rate the RTL2832U delivers without dropping samples. */
const MAX_FS = 2_560_000;
/** The decoders' rate (as on HackRF): Mode S at 2 MS/s like dump1090 on the same sticks, APRS, digital voice, radiosondes and
 *  VDL2 at their own rates decimated from it. */
const DECODER_FS = 2_000_000;
/** The device monitor's rate: ±1.08 MHz usable around where the stick tunes (see senseCenter). */
const SENSE_FS = 2_400_000;
/** The R820T/R828D gain in the 3.5 dB steps webrtlsdr sets (LNA and mixer together), 0–52.5 dB. */
const GAIN_STEP = 3.5;
const MAX_GAIN = 15 * GAIN_STEP;
/** Streaming level aimed at, RMS of the u8 samples around 127.5: about -16 dBFS, as HackRF's captures. */
const TARGET_RMS = 20;
/** For pulses between long quiet stretches (aircraft, sensors, APRS, DMR, sondes): noise this low leaves them 20 dB
 *  of headroom. */
const PULSE_RMS = 6;
/** Clipped samples a level probe tolerates. */
const CLIP = 0.002;
/** Automatic sweep: a step goes up a notch when it stayed under this RMS (a notch is 1.5× the RMS, so it lands well
 *  short of clipping and the gain settles instead of see-sawing). */
const RAISE_BELOW_RMS = 15;
/** Automatic sweep rows are brought to the levels a 30 dB gain gives (the old default), so the map's scale and the
 *  detector's history stay put whatever gain a step ran at. */
const REF_GAIN = 30;
/** The automatic sweep's gain goes no higher: past it the R820T's noise rises with the signal and strong
 *  transmitters a few MHz away start to overload it. */
const MAX_SWEEP_GAIN = 42;
/** Captures, listening and decoders go no higher. The probes see only what is inside the band, not the strong
 *  transmitters beside it that overload the R820T past this: on a roof antenna with a mast amplifier a DAB block was
 *  best at 38.6 dB, its null symbol fading at 42 dB and gone in clipping at 49.6 dB, where the probes had taken a
 *  quiet block. */
const MAX_STREAM_GAIN = 11 * GAIN_STEP;

type Capture = Extract<ToRadio, { type: "capture" }>;
type Listen = { freqHz: number; settings: ListenSettings; deemphasisUs: number };
/** A decoder that follows a stream: aircraft, devices, APRS, DMR, radiosondes, VDL2, ACARS, AIS. One at a time, as
 *  on HackRF; a new one ends the one before. */
type Session = {
  kind: "track" | "sense" | "aprs" | "dmr" | "sonde" | "vdl2" | "acars" | "ais";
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
/** The scan's gain setting: dB, or null for automatic. */
let gainSetting: number | null = null;
/** The automatic sweep's gain wherever nothing is too loud; raised after a pass whose loudest step had plenty of
 *  room. */
let autoSweepGain = REF_GAIN;
/** Steps of the automatic sweep with a gain of their own, lower: a strong transmitter clipped them (DVB-T, LTE next
 *  door). Keyed by the step's centre in 100 kHz. One loud band no longer deafens the whole sweep. */
const stepGains = new Map<number, number>();
/** The loudest RMS of a step at autoSweepGain in this pass. */
let passRms = 0;
/** The gain the stick is at while it sweeps; null when something else set it. */
let sweepAt: number | null = null;
/** Streaming gain that worked, and the highest one that did not clip, per 10 MHz. */
const gainMemory = new Map<number, number>();
const gainCeiling = new Map<number, number>();
const quantGain = (g: number) => Math.max(0, Math.min(MAX_GAIN, Math.round(g / GAIN_STEP) * GAIN_STEP));
/** The sweep's gain around `hz`: a streaming probe starts from it. */
function sweepGainAt(hz: number): number {
  if (gainSetting !== null) return gainSetting;
  for (const [k, g] of stepGains) if (Math.abs(k * 1e5 - hz) < 1e6) return g;
  return autoSweepGain;
}

let sw: Sweep | null = null;
let gridPosted = false;
/** What the stick receives outside the sweep, for the map and the waterfall (on the grid last sent). */
const live = new LiveSpectrum(post);
/** The sweep state goes once the loop is between two pieces of work (a step may be half way). */
let discard = false;
/** The stick is set up for the sweep (sample rate, gain); captures and listening change both. */
let sweepReady = false;
let sweepFs = SWEEP_FS;
let chain: ListenChain | DabChain | null = null;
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

/** A sweep that keeps failing is tried again after these pauses, with the stick reopened, before it gives up: a stick
 *  that a hub or the computer's power saving cut off for a while comes back. */
const SWEEP_RETRY_S = [2, 5, 15, 30, 60];
let sweepFailures = 0;
let retryAt = 0;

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
    // a sweep waiting to be tried again; anything else asked for meanwhile goes first
    if (job === "sweep" && Date.now() < retryAt) {
      await Promise.race([sleep(retryAt - Date.now()), new Promise<void>((r) => (wake = r))]);
      wake = null;
      continue;
    }
    try {
      if (capture) await runCapture(capture);
      else if (listen) await runListen(listen);
      else if (s) await runSession(s);
      else if (scan) await sweepStep(scan);
      stalls = 0;
      if (job === "sweep") sweepFailures = 0;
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
        } else if (usb && sweepFailures < SWEEP_RETRY_S.length) {
          const wait = SWEEP_RETRY_S[sweepFailures++];
          retryAt = Date.now() + wait * 1000;
          post({ type: "error", message: `RTL-SDR: ${message}` });
          await reopen().catch(() => {});
          continue;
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
    await deadline(dev.resetBuffer());
    sweepAt = null;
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
    const grid = { startHz: w.asm.start_hz(), binHz: w.asm.bin_hz(), bins: w.asm.bins() };
    post({ type: "grid", grid });
    live.setGrid(grid);
    gridPosted = true;
  }
  const t0 = performance.now();
  const f = w.centers[w.i];
  const stepKey = Math.round(f / 1e5);
  const g = gainSetting ?? stepGains.get(stepKey) ?? autoSweepGain;
  if (g !== sweepAt) {
    await deadline(dev.setGain(g));
    sweepAt = g;
  }
  await deadline(dev.setCenterFrequency(f));
  // one read: the first part is still the old frequency and gain
  const data = await readIq(dev, SETTLE_SAMPLES + STEP_SAMPLES);
  if (w !== sw || discard) return;
  if (data.length <= SETTLE_SAMPLES * 2) return; // a short read: the same step again
  const body = data.subarray(SETTLE_SAMPLES * 2);
  if (gainSetting === null) {
    const { rms, clip } = level(body);
    if (g === autoSweepGain) passRms = Math.max(passRms, rms);
    stepLevel(stepKey, g, rms, clip);
  }
  // on the scale of REF_GAIN whatever this step ran at; a set gain is shown as it is
  w.asm.set_offset_db(gainSetting === null ? g - REF_GAIN : 0);
  w.asm.push(body, f, sweepFs);
  w.bytes += data.length - SETTLE_SAMPLES * 2;
  w.i++;
  const now = performance.now();
  w.busyMs += now - t0;
  if (w.i >= w.centers.length) {
    const row = w.asm.take_row();
    if (w.gaps) w.lastRow = fillGaps(row, w.lastRow);
    nextSweepGain(w.asm.usable() * sweepFs * 0.95);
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

/** A step of the automatic sweep measured at `g`, for its next pass: down where it clipped (to about the streaming
 *  level, at least two notches: clipping hides how loud it really is), back up a notch at a time once there is room,
 *  never above the sweep's gain. */
function stepLevel(key: number, g: number, rms: number, clip: number) {
  let next = g;
  if (clip > CLIP) next = quantGain(Math.min(g - 2 * GAIN_STEP, g + 20 * Math.log10(TARGET_RMS / rms)));
  else if (g < autoSweepGain && rms < RAISE_BELOW_RMS) next = g + GAIN_STEP;
  if (next >= autoSweepGain) stepGains.delete(key);
  else stepGains.set(key, next);
}

/** After a pass of the automatic sweep: its gain up a notch if even the loudest step at it had plenty of room (a weak
 *  antenna, a quiet place); loud steps have their own. Lowered steps side by side (one DVB-T multiplex, a band of
 *  LTE carriers) share the lowest gain among them: the R820T's notches are not quite 3.5 dB, so steps of one wide
 *  transmitter at different gains make a staircase the detector cuts into pieces. */
function nextSweepGain(stepHz: number) {
  if (gainSetting === null && passRms > 0 && passRms < RAISE_BELOW_RMS && autoSweepGain < MAX_SWEEP_GAIN) {
    autoSweepGain = quantGain(autoSweepGain + GAIN_STEP);
  }
  passRms = 0;
  const keys = [...stepGains.keys()].sort((a, b) => a - b);
  const next = stepHz / 1e5 + 1;
  for (let i = 0; i < keys.length; ) {
    let j = i + 1;
    while (j < keys.length && keys[j] - keys[j - 1] <= next) j++;
    const run = keys.slice(i, j);
    const low = Math.min(...run.map((k) => stepGains.get(k)!));
    for (const k of run) stepGains.set(k, low);
    i = j;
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

// ---------- live spectrum ----------

/** The spectrum of `iq` (the stick's u8, tuned to `centerHz` at `fs`, at gain `g`) for the map and the waterfall
 *  while the stick does something other than sweep. Before any sweep it gets a grid over the stick's whole range. */
function liveSpectrum(iq: Uint8Array, centerHz: number, fs: number, g: number, now = false) {
  if (!live.hasGrid()) {
    const asm = new RtlSweep(range.minHz, range.maxHz, MAX_BIN_HZ, FFT);
    const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
    asm.free();
    post({ type: "grid", grid });
    live.setGrid(grid);
  }
  // on the sweep's scale: its rows are at REF_GAIN (automatic) or at the gain set by hand
  live.push(iq, centerHz, fs, g - (gainSetting ?? REF_GAIN), now);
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

/** At least `samples` of IQ in one read, rounded up to whole 512-byte USB packets (a read that ends inside one
 *  fails). Right after a buffer reset the endpoint may still be stalled and webrtlsdr hands back zeros: read again. */
async function readIq(dev: RtlDevice, samples: number): Promise<Uint8Array> {
  const n = Math.ceil(samples / 256) * 256;
  for (let i = 0; ; i++) {
    const b = new Uint8Array((await deadline(dev.readSamples(n))).data);
    if (i === 2 || !b.subarray(0, 64).every((v) => v === 0)) return b;
  }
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

/** The gain that brings what is at `centerHz` to about `target` RMS without clipping, from a few short probes; the
 *  stick must be tuned and at its rate. Starts from what worked here before and stays under the highest gain that
 *  did not clip here (a capture that clipped lowered it). */
async function autoGain(dev: RtlDevice, centerHz: number, fs: number, target = TARGET_RMS): Promise<number> {
  const key = Math.round(centerHz / 10e6);
  const ceiling = Math.min(gainCeiling.get(key) ?? MAX_GAIN, MAX_STREAM_GAIN);
  let g = Math.min(ceiling, quantGain(gainMemory.get(key) ?? sweepGainAt(centerHz)));
  // one read per probe, 30 ms after 10 ms that are still unsettled; a stream would take three times as long
  const settle = Math.round(fs * 0.01);
  const probe = settle + Math.round(fs * 0.03);
  await deadline(dev.resetBuffer());
  for (let i = 0; i < 4; i++) {
    await deadline(dev.setGain(g));
    const { rms, clip } = level((await readIq(dev, probe)).subarray(settle * 2));
    const off = 20 * Math.log10(target / Math.max(rms, 0.5));
    // within a notch of the target is close enough: the notches are uneven, closer see-saws between two of them
    if (clip <= CLIP && Math.abs(off) <= GAIN_STEP) break;
    let next = g + off;
    if (clip > CLIP) next = Math.min(next, g - 2 * GAIN_STEP);
    next = Math.min(ceiling, quantGain(next));
    if (next === g) break;
    g = next;
    if (i === 3) await deadline(dev.setGain(g));
  }
  gainMemory.set(key, g);
  return g;
}

/** A capture clipped at `g` here: the highest gain to use here from now on, and the next try's. */
function clipped(centerHz: number, g: number, clip: number): number {
  const next = quantGain(g - (clip > 0.2 ? 6 : clip > 0.02 ? 4 : 2) * GAIN_STEP);
  gainCeiling.set(Math.round(centerHz / 10e6), next);
  gainMemory.set(Math.round(centerHz / 10e6), next);
  return next;
}

async function runCapture(c: Capture) {
  const dev = await device();
  sweepReady = false;
  if (c.pulses) return pulseCapture(dev, c);
  if (c.narrow) return narrowCapture(dev, c);
  if (c.sampleRate > MAX_FS) throw new Error(`${c.sampleRate / 1e6} MS/s is more than RTL-SDR delivers`);
  await deadline(dev.setSampleRate(c.sampleRate));
  await deadline(dev.setCenterFrequency(c.centerHz));
  const settle = Math.round(c.sampleRate * 0.01) * 2; // the first 10 ms after tuning are unsettled
  const bytes = Math.round(c.sampleRate * c.seconds) * 2;
  let g = await autoGain(dev, c.centerHz, c.sampleRate);
  for (let tries = 0; ; tries++) {
    const body = (await receive(settle + bytes)).slice(settle);
    liveSpectrum(body, c.centerHz, c.sampleRate, g, true);
    const { rms, clip } = level(body);
    // clipped (bursts the short probes missed): once more with less gain, by how much it clipped
    if (clip > 0.005 && tries < 2 && g > 0) {
      g = clipped(c.centerHz, g, clip);
      await deadline(dev.setGain(g));
      continue;
    }
    toCs8(body);
    post({ type: "capture", id: c.id, cs8: body.buffer, sampleRate: c.sampleRate, centerHz: c.centerHz, vga: g, rms }, [body.buffer]);
    return;
  }
}

/** A long capture of a narrow band, moved to zero and decimated in WASM as it comes. */
async function narrowCapture(dev: RtlDevice, c: Capture) {
  await deadline(dev.setSampleRate(NARROW_FS));
  await deadline(dev.setCenterFrequency(c.centerHz - OFFSET_HZ));
  const g = await autoGain(dev, c.centerHz - OFFSET_HZ, NARROW_FS);
  const nc = new NarrowCapture(NARROW_FS, OFFSET_HZ, Math.round(NARROW_FS / c.sampleRate));
  const tuned = c.centerHz - OFFSET_HZ;
  try {
    const want = Math.round(c.sampleRate * c.seconds);
    let skip = Math.round(NARROW_FS * 0.01) * 2;
    await stream((b) => {
      if (skip > 0) {
        const k = Math.min(skip, b.length);
        b = b.subarray(k);
        skip -= k;
      }
      liveSpectrum(b, tuned, NARROW_FS, g);
      toCs8(b);
      nc.push(b);
      return nc.samples() < want;
    });
    const cs8 = nc.finish();
    const buf = cs8.buffer as ArrayBuffer;
    post({ type: "capture", id: c.id, cs8: buf, sampleRate: c.sampleRate, centerHz: c.centerHz, vga: g, rms: 0 }, [buf]);
  } finally {
    nc.free();
  }
}

/** Several seconds of a radar's band, of which only the pulses are kept (dsp/src/radar.rs), tuned to the target: the
 *  detector takes out the DC spike. */
async function pulseCapture(dev: RtlDevice, c: Capture) {
  if (c.sampleRate > MAX_FS) throw new Error(`${c.sampleRate / 1e6} MS/s is more than RTL-SDR delivers`);
  await deadline(dev.setSampleRate(c.sampleRate));
  await deadline(dev.setCenterFrequency(c.centerHz));
  // low: the noise a few levels up, so that the beam's pulses, 30 dB over the sidelobes, are not cut off
  const g = await autoGain(dev, c.centerHz, c.sampleRate, PULSE_RMS);
  const pc = new PulseCapture(c.sampleRate);
  try {
    const want = Math.round(c.sampleRate * c.seconds);
    let skip = Math.round(c.sampleRate * 0.01) * 2;
    await stream((b) => {
      if (skip > 0) {
        const k = Math.min(skip, b.length);
        b = b.subarray(k);
        skip -= k;
      }
      liveSpectrum(b, c.centerHz, c.sampleRate, g);
      toCs8(b);
      pc.push(b);
      return pc.samples() < want;
    });
    const bytes = pc.finish();
    const buf = bytes.buffer as ArrayBuffer;
    post({ type: "capture", id: c.id, cs8: buf, sampleRate: c.sampleRate, centerHz: c.centerHz, vga: g, rms: 0 }, [buf]);
  } finally {
    pc.free();
  }
}

async function runListen(req: Listen) {
  const dev = await device();
  sweepReady = false;
  // DAB tuned to the block centre: its middle carrier is empty, so the DC spike costs nothing
  const dab = req.settings.mode === "dab";
  const fs = dab ? DAB_FS : LISTEN_FS;
  const center = dab ? req.freqHz : req.freqHz - OFFSET_HZ;
  await deadline(dev.setSampleRate(fs));
  await deadline(dev.setCenterFrequency(center));
  const g = await autoGain(dev, center, fs);
  const c = dab ? new DabChain(fs, center, req.freqHz, req.settings, post) : new ListenChain(fs, center, req.freqHz, req.settings, req.deemphasisUs, rds, post);
  chain = c;
  post({ type: "listening", freqHz: req.freqHz });
  try {
    await stream((b) => {
      if (listen !== req || !usb) return false;
      liveSpectrum(b, center, fs, g);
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

/** The stick tuned for `s`, its samples to the decoder until a stop or another session replaces it. */
async function runSession(s: Session) {
  try {
    const dev = await device();
    sweepReady = false;
    await deadline(dev.setSampleRate(s.fs));
    await deadline(dev.setCenterFrequency(s.centerHz));
    // VDL2's aircraft arrive a little over the noise and need the full level; the rest are pulses with quiet between
    const g = await autoGain(dev, s.centerHz, s.fs, ["vdl2", "acars", "ais"].includes(s.kind) ? TARGET_RMS : PULSE_RMS);
    if (session !== s) return;
    s.begin();
    let last = performance.now();
    await stream((b) => {
      if (session !== s || !usb) return false;
      liveSpectrum(b, s.centerHz, s.fs, g);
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
  let d: { bursts: DmrListener; voice: VoiceListener } | null = null;
  return {
    kind: "dmr",
    centerHz: freqHz - OFFSET_HZ,
    fs: DECODER_FS,
    begin() {
      if (d) return;
      d = { bursts: new DmrListener(DECODER_FS, OFFSET_HZ), voice: new VoiceListener(DECODER_FS, OFFSET_HZ) };
      post({ type: "dmrListening", freqHz });
    },
    push(b) {
      d?.bursts.push(b);
      d?.voice.push(b);
    },
    report() {
      if (d) post({ type: "dmr", summary: d.bursts.summary() as DmrSummary, recent: d.bursts.recent() as DmrBurst[], voice: d.voice.summary() as VoiceReport, seconds: d.bursts.seconds() });
    },
    end(announce) {
      d?.bursts.free();
      d?.voice.free();
      d = null;
      if (announce) post({ type: "dmrListening", freqHz: null });
    },
  };
}

/** Radiosondes (400–406 MHz). */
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
      if (so) post({ type: "sondes", sondes: so.sondes() as Sonde[], unnamed: so.unnamed() ?? null, frames: so.frames(), seconds: so.seconds() });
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

/** ACARS on every channel within 1 MHz of `freqHz`, which is on their 25 kHz raster, as on HackRF. */
function acarsSession(freqHz: number): Session {
  let a: AcarsListener | null = null;
  return {
    kind: "acars",
    centerHz: freqHz,
    fs: DECODER_FS,
    begin() {
      if (a) return;
      a = new AcarsListener(DECODER_FS, freqHz);
      post({ type: "acarsListening", freqHz });
    },
    push: (b) => a?.push(b),
    report() {
      if (a) post({ type: "acars", summary: a.summary() as AcarsSummary, seconds: a.seconds() });
    },
    end(announce) {
      a?.free();
      a = null;
      if (announce) post({ type: "acarsListening", freqHz: null });
    },
  };
}

/** AIS on both channels, `freqHz` halfway between them. */
function aisSession(freqHz: number): Session {
  const centerHz = freqHz - OFFSET_HZ;
  let a: AisListener | null = null;
  return {
    kind: "ais",
    centerHz,
    fs: DECODER_FS,
    begin() {
      if (a) return;
      a = new AisListener(DECODER_FS, centerHz);
      post({ type: "aisListening", freqHz });
    },
    push: (b) => a?.push(b),
    report() {
      if (a) post({ type: "ais", summary: a.summary() as AisSummary, seconds: a.seconds() });
    },
    end(announce) {
      a?.free();
      a = null;
      if (announce) post({ type: "aisListening", freqHz: null });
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
    case "acars":
      return acarsSession(m.freqHz);
    case "ais":
      return aisSession(m.freqHz);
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
  stopAcars: "acars",
  stopAis: "ais",
};

onmessage = async (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  try {
    if (m.type === "open") await open(m.vendorId, m.productId, m.serial, m.nth);
    else if (m.type === "scan") {
      scan = m.settings;
      sweepFailures = 0;
      retryAt = 0;
      gainSetting = m.settings.rtlGain;
      sweepReady = false;
      poke();
    } else if (m.type === "gains") {
      gainSetting = m.rtlGain;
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
      // an IQ recording among them would wait for ever
      for (const c of captures) post({ type: "captureFailed", id: c.id, message: "RTL-SDR: stopped before it began" });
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
