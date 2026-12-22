// Owns the HackRF: WebUSB transfers, sweep assembly, IQ captures, FM listening and aircraft tracking (Rust/WASM)
// run here, off the UI thread. The radio does one thing at a time; captures, listening and tracking pause the sweep.
import init, { AcarsListener, AdsbTracker, AisListener, AprsListener, DmrListener, HackrfSweep, NarrowCapture, PulseCapture, SondeListener, Vdl2Listener, VoiceListener, fft_size, sweep_range_mhz } from "../dsp/pkg/sdretriever_dsp.js";
import { HackRF, SWEEP, type Gains } from "./hackrf.ts";
import { DabChain } from "./dab-chain.ts";
import { IsmClient } from "./ism-client.ts";
import { ListenChain } from "./listen-chain.ts";
import { LiveSpectrum } from "./live.ts";
import { RdsClient } from "./rds-client.ts";
import { scope } from "./scope.ts";
import { AMP_DB, REF_GAIN, SweepGain } from "./sweep-gain.ts";
import { WPAN_STRETCH_S, wpanRange, wpanStretches } from "../zigbee.ts";
import { findDevice, openRetrying, type AcarsSummary, type Aircraft, type AisSummary, type AprsHeard, type AprsStation, type DmrBurst, type DmrSummary, type Sonde, type Vdl2Summary, type VoiceReport, type FromRadio, type HackrfGains, type ListenSettings, type ScanSettings, type ToRadio } from "./protocol.ts";

const ready = init();
let radio: HackRF | null = null;
let assembler: HackrfSweep | null = null;
let asmKey = "";
let sweep = 0;
/** The sweep to come back to after a capture or listening. */
let lastScan: ScanSettings | null = null;
/** A sweep was asked for while a session held the radio: it starts afresh (its grid to the UI) when the session ends. */
let deferred = false;
/** Recognition goes through its list: no sweeping between its captures. */
let hold = false;
let listener: ListenChain | DabChain | null = null;
let tracker: AdsbTracker | null = null;
/** The sweep's automatic gain, kept for when it comes back to the same range (null: set by hand). */
let auto: SweepGain | null = null;
let autoKey = "";
/** The last whole row, for the bins a row comes without (bands left out, loud steps). */
let lastRow: Float32Array | null = null;
/** The sweep goes on after this many ms at a lower gain, even without some of its steps. */
const TIER_MS = 1000;

/** LNA + VGA that gave a good level last time, per 10 MHz, so captures start close to the right gain. */
const gainMemory = new Map<number, number>();

const LNA = 40;
const MAX_GAIN = LNA + 62;
const TARGET_RMS = 20; // int8 levels: enough above quantisation, far from clipping (see skany/korpus)
const PULSE_RMS = 5; // radar captures: room for pulses 28 dB over the noise

let rdsClient: RdsClient | null = null;

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

/** What the radio receives outside the sweep, for the map and the waterfall (on the sweep's grid). */
const live = new LiveSpectrum(post);
const totalDb = (g: Gains) => g.lna + g.vga + (g.amp ? AMP_DB : 0);

/** The grid of a sweep over the whole range at the usual bins, for what the radio receives before it has swept. */
function wholeRange() {
  const [lo, hi] = sweep_range_mhz(1, 6000, 20);
  const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, 100_000), SWEEP.sampleRate);
  const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
  asm.free();
  return grid;
}

/** `r.startReceive` with what comes in also going to the map and the waterfall, on the sweep's scale. */
function receiveLive(r: HackRF, centerHz: number, fs: number, g: Gains, onData: (d: DataView) => void, filterHz?: number) {
  const sw = lastScan?.hackrf;
  const scale = sw?.auto ? REF_GAIN : sw ? totalDb(sw) : totalDb(g);
  const offset = totalDb(g) - scale;
  live.needGrid(wholeRange);
  return r.startReceive(
    centerHz,
    fs,
    g,
    (d) => {
      if (live.due()) live.pushCs8(new Uint8Array(d.buffer, d.byteOffset, d.byteLength), centerHz, fs, offset);
      onData(d);
    },
    filterHz,
  );
}

/** A session's stream, watched: USB transfers have no timeout of their own, and a stream that stops (or a transfer
 *  that fails) would leave the session on with nothing coming in. */
type Watched = { type: ToRadio["type"]; start: () => Promise<void>; token: object | null; at: number; restarted: number };
let watched: Watched | null = null;
let watchdog: ReturnType<typeof setInterval> | undefined;
let lastCheck = 0;
const STALL_MS = 3000;

/** `receiveLive` for a session of `type`. A stream that stalls starts again; one that stalls again within a minute
 *  ends the session, and the sweep goes on. */
async function receiveSession(type: ToRadio["type"], r: HackRF, centerHz: number, fs: number, g: Gains, onData: (d: DataView) => void, filterHz?: number) {
  // a session that moves on (another band, another channel) keeps its count
  const w: Watched = { type, token: null, at: performance.now(), restarted: watched?.type === type ? watched.restarted : -Infinity, start: async () => {} };
  w.start = async () => {
    await receiveLive(r, centerHz, fs, g, (d) => {
      w.at = performance.now();
      onData(d);
    }, filterHz);
    w.token = r.streaming;
    w.at = performance.now();
  };
  watched = w;
  await w.start();
  lastCheck = performance.now();
  watchdog ??= setInterval(checkStream, 1000);
}

function checkStream() {
  const w = watched;
  const now = performance.now();
  // a worker that was held up (a busy page) says nothing about the radio: the next check decides
  const late = now - lastCheck > 2500;
  lastCheck = now;
  // ended, or the radio went on to something else: the session's own stop, the sweep
  if (!w || !radio || radio.streaming !== w.token) {
    if (watched === w) watched = null;
    if (!watched) {
      clearInterval(watchdog);
      watchdog = undefined;
    }
    return;
  }
  if (late) w.at = now;
  if (now - w.at < STALL_MS) return;
  w.at = now;
  queue = queue
    .then(async () => {
      if (watched !== w || radio?.streaming !== w.token) return;
      if (performance.now() - w.restarted > 60_000) {
        w.restarted = performance.now();
        try {
          await w.start();
          return;
        } catch {
          // a radio that cannot even start a stream: the session ends below
        }
      }
      watched = null;
      post({ type: "error", message: "HackRF: no data for 3 s" });
      await failedStart(w.type);
    })
    .catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
}

async function open(vendorId: number, productId: number, serial: string, nth?: number) {
  await ready;
  const dev = await findDevice(vendorId, productId, serial, nth);
  radio = await openRetrying(dev, () => HackRF.open(dev));
  const [board, firmware] = await Promise.all([radio.board(), radio.firmware()]);
  post({ type: "opened", name: board, detail: firmware, minHz: 1e6, maxHz: 6000e6 });
}

/** Starts (or, with `resume`, restarts on the same grid without telling the UI) the sweep. */
async function scan(s: ScanSettings, resume = false) {
  if (!radio) throw new Error("HackRF is not open");
  const r = radio;
  lastScan = s;
  const [lo, hi] = sweep_range_mhz(Math.max(1, Math.floor(s.loMhz)), Math.min(6000, Math.ceil(s.hiMhz)), 20);
  const ranges = sweepRanges(lo, hi, s.skipMhz ?? [], s.focusMhz ?? []);
  // a restart on the same grid (other bands skipped) keeps the detector's history
  const key = `${lo}|${hi}|${s.binHz}`;
  const sameGrid = assembler !== null && asmKey === key;
  if (asmKey !== key) lastRow = null;
  asmKey = key;
  assembler?.free();
  const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, s.binHz), SWEEP.sampleRate);
  assembler = asm;
  const g = (auto = chooseGain(s.hackrf, lo, hi));
  if (g) {
    g.swept.fill(0);
    for (const [a, b] of ranges) g.swept.fill(1, (a - lo) / STEP_MHZ, (b - lo) / STEP_MHZ);
    if (!resume) g.restart();
  }
  let waiting = !resume;
  const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
  if (!resume && !sameGrid) post({ type: "grid", grid });
  live.setGrid(grid);
  let tier = 0;
  let tierAt = 0;
  let lastT = 0;
  let lastBytes = 0;

  /** Sweeps from the bottom again, at the usual gain (tier 0) or over the loud steps of a lower one. HackRF cannot
   *  change its gain while sweeping: one time in twenty it sends nothing more (Mayhem 2.4.0, any gain request). */
  const start = async (t: number) => {
    tier = t;
    tierAt = lastT = performance.now();
    lastBytes = 0;
    asm.set_tiers(g?.tiers() ?? new Uint8Array());
    asm.restart(g?.offsetDb(t) ?? 0, t);
    await r.startSweep(t ? joinSteps(g!.stepsAt(t).map((k) => lo + k * STEP_MHZ)) : ranges, g?.gains(t) ?? s.hackrf, onData);
    r.done().catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
  };
  /** The same from the stream itself, unless a message to come has ended the sweep. */
  let restarting = false;
  const restart = (t: number) => {
    restarting = true;
    enqueue(async () => {
      if (assembler === asm) await start(t);
      restarting = false;
    });
  };

  const onData = (d: DataView) => {
    if (assembler !== asm) return;
    const rows = asm.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
    const now = performance.now();
    if (tier > 0) {
      if (restarting || (!asm.tier_done() && now - tierAt < TIER_MS)) return;
      g!.visited(tier, asm.take_levels(), now);
      restart(g!.due());
      return;
    }
    const row = rows ? asm.take_row() : undefined;
    if (!row) return;
    const sweepMs = (now - lastT) / rows;
    const mbps = (r.bytes - lastBytes) / (now - lastT) / 1000;
    lastT = now;
    lastBytes = r.bytes;
    let partial = false;
    if (g && !restarting) {
      const { found, changed } = g.row(asm.take_levels(), now);
      const due = g.due();
      // steps found loud came clipped: the row goes without them. At the start it is only for show until the
      // lower gains have been to them
      blank(row, asm, found);
      partial = waiting && due > 0;
      asm.set_tiers(g.tiers());
      if (changed || due) restart(changed ? 0 : due);
    }
    if (!partial) {
      waiting = false;
      if (g || ranges.length > 1) lastRow = fillGaps(row, lastRow);
      sweep++;
    }
    post({ type: "row", row, partial, sweep, sweepMs, mbps }, [row.buffer]);
  };
  await start(g?.due() ?? 0);
}

/** The sweep's automatic gain (null: set by hand). What it learned about a range stays. */
function chooseGain(g: HackrfGains, lo: number, hi: number): SweepGain | null {
  if (!g.auto) return null;
  const key = `${lo}|${hi}|${g.amp}`;
  const known = auto && autoKey === key ? auto : new SweepGain((hi - lo) / STEP_MHZ, g.amp);
  autoKey = key;
  return known;
}

/** Takes these 20 MHz steps out of a row. */
function blank(row: Float32Array, asm: HackrfSweep, steps: number[]) {
  const perStep = (STEP_MHZ * 1e6) / asm.bin_hz();
  for (const k of steps) row.fill(NaN, Math.floor(k * perStep), Math.ceil((k + 1) * perStep));
}

const STEP_MHZ = 20;
const MAX_RANGES = 10; // what HackRF's sweep mode takes

/** lo..hi in 20 MHz steps, leaving out steps that lie wholly in a skipped band or (with a focus) touch none of
 *  the focus bands. The first step always stays: the assembler starts a new row when the sweep comes back to it. */
function sweepRanges(lo: number, hi: number, skip: [number, number][], focus: [number, number][]): [number, number][] {
  const steps: number[] = [];
  for (let f = lo; f < hi; f += STEP_MHZ) {
    const outside = focus.length > 0 && !focus.some(([a, b]) => f < b && f + STEP_MHZ > a);
    const skipped = f > lo && (outside || skip.some(([a, b]) => f >= a && f + STEP_MHZ <= b));
    if (!skipped) steps.push(f);
  }
  return joinSteps(steps);
}

/** 20 MHz steps starting at these MHz as the ranges HackRF sweeps. */
function joinSteps(steps: number[]): [number, number][] {
  const out: [number, number][] = [];
  for (const f of steps) {
    const last = out.at(-1);
    if (last && last[1] === f) last[1] = f + STEP_MHZ;
    else out.push([f, f + STEP_MHZ]);
  }
  // too many pieces: close the narrowest gaps
  while (out.length > MAX_RANGES) {
    let k = 0;
    for (let i = 1; i < out.length - 1; i++) if (out[i + 1][0] - out[i][1] < out[k + 1][0] - out[k][1]) k = i;
    out.splice(k, 2, [out[k][0], out[k + 1][1]]);
  }
  return out;
}

/** Bins of skipped bands keep the last spectrum seen there (or the row's median before any): the detector needs
 *  whole rows. Returns a copy for next time. */
function fillGaps(row: Float32Array, last: Float32Array | null): Float32Array {
  if (last?.length !== row.length) last = null;
  let median: number | undefined;
  const middle = () => {
    const finite = row.filter((v) => !Number.isNaN(v)).sort();
    return finite.length ? finite[finite.length >> 1] : 0;
  };
  for (let i = 0; i < row.length; i++) {
    if (Number.isNaN(row[i])) row[i] = last ? last[i] : (median ??= middle());
  }
  return row.slice();
}

async function pauseSweep(): Promise<boolean> {
  const wasSweeping = assembler !== null;
  assembler?.free();
  assembler = null;
  await radio!.stop();
  return wasSweeping;
}

/** Receives exactly `bytes` of IQ at a fixed frequency. */
async function receive(centerHz: number, fs: number, g: Gains, bytes: number, filterHz?: number): Promise<Uint8Array> {
  const r = radio!;
  const out = new Uint8Array(bytes);
  let filled = 0;
  let done!: () => void;
  const full = new Promise<void>((res) => (done = res));
  await receiveLive(r, centerHz, fs, g, (d) => {
    if (filled >= bytes) return;
    const chunk = new Uint8Array(d.buffer, d.byteOffset, Math.min(d.byteLength, bytes - filled));
    out.set(chunk, filled);
    filled += chunk.length;
    if (filled >= bytes) done();
  }, filterHz);
  // a stream that stalls (it happened once at 20 MS/s) must not hold the sweep forever
  let seen = 0;
  let timer: ReturnType<typeof setInterval> | undefined;
  const stalled = new Promise<never>((_, reject) => {
    timer = setInterval(() => {
      if (filled === seen) reject(new Error("HackRF: no data for 3 s"));
      seen = filled;
    }, 3000);
  });
  try {
    await Promise.race([full, r.done(), stalled]);
  } finally {
    clearInterval(timer);
    await r.stop();
  }
  return out;
}

function level(iq: Uint8Array, skip: number): { rms: number; clip: number } {
  let sum = 0;
  let clip = 0;
  for (let i = skip; i < iq.length; i++) {
    const v = (iq[i] << 24) >> 24; // int8
    sum += v * v;
    if (v >= 127 || v <= -127) clip++;
  }
  const n = Math.max(1, iq.length - skip);
  return { rms: Math.sqrt(sum / n), clip: clip / n };
}

/** Highest LNA + VGA that did not clip, per 10 MHz: strong bursts (a Wi-Fi router next door, 3% of the time) slip
 *  past autoGain's short probes, which then set the gain for the noise between them. */
const gainCeiling = new Map<number, number>();

/** A total gain as LNA (8 dB steps, kept high for the noise figure) and VGA (2 dB steps). */
function splitGain(total: number): Gains {
  const lna = Math.max(0, Math.min(LNA, Math.floor(total / 8) * 8));
  return { lna, vga: Math.max(0, Math.min(62, Math.floor((total - lna) / 2) * 2)), amp: false };
}

/** A few short test receptions to set the gain so the converter sees ~`target` RMS without clipping: VGA first,
 *  next to a strong transmitter LNA too. */
async function autoGain(centerHz: number, fs: number, target = TARGET_RMS): Promise<Gains> {
  const key = Math.round(centerHz / 10e6);
  const ceiling = gainCeiling.get(key) ?? MAX_GAIN;
  let total = Math.min(ceiling, gainMemory.get(key) ?? LNA + 30);
  for (let i = 0; i < 4; i++) {
    const probe = await receive(centerHz, fs, splitGain(total), Math.round(fs * 0.03) * 2);
    const { rms, clip } = level(probe, Math.round(fs * 0.01) * 2); // the first 10 ms after tuning are unsettled
    let next = total + 20 * Math.log10(target / Math.max(rms, 0.5));
    if (clip > 0.002) next = Math.min(next, total - 6);
    next = Math.max(0, Math.min(ceiling, Math.round(next / 2) * 2));
    if (Math.abs(next - total) < 3) break;
    total = next;
  }
  gainMemory.set(key, total);
  return splitGain(total);
}

const inSession = () => !!(listener || tracker || senseToken || aprs || dmr || sonde || vdl2 || acars || ais);

async function capture(id: number, centerHz: number, fs: number, seconds: number, filterHz?: number) {
  if (!radio) throw new Error("HackRF is not open");
  if (inSession()) throw new Error("HackRF is busy listening");
  const resume = await pauseSweep();
  try {
    const key = Math.round(centerHz / 10e6);
    let g = await autoGain(centerHz, fs);
    const settle = Math.round(fs * 0.01) * 2;
    for (let tries = 0; ; tries++) {
      const iq = await receive(centerHz, fs, g, settle + Math.round(fs * seconds) * 2, filterHz);
      const body = iq.slice(settle);
      const { rms, clip } = level(body, 0);
      // clipped: once more with less gain, by how much it clipped
      if (clip > 0.005 && tries < 3 && g.lna + g.vga > 0) {
        const total = Math.max(0, g.lna + g.vga - (clip > 0.2 ? 30 : clip > 0.02 ? 20 : 12));
        gainCeiling.set(key, total);
        g = splitGain(total);
        continue;
      }
      post({ type: "capture", id, cs8: body.buffer, sampleRate: fs, centerHz, vga: g.vga, rms }, [body.buffer]);
      break;
    }
  } finally {
    if (resume && lastScan && !hold) await scan(lastScan, true);
  }
}

const NARROW_FS = 2_000_000;
const NARROW_OFFSET = 300e3; // the target off HackRF's DC spike

/** A long capture of a narrow band: streamed at 2 MS/s beside the target, moved to zero and decimated in WASM as
 *  it comes, so 20 s take a few MB instead of 80. */
async function narrowCapture(id: number, centerHz: number, outRate: number, seconds: number) {
  if (!radio) throw new Error("HackRF is not open");
  if (inSession()) throw new Error("HackRF is busy listening");
  const r = radio;
  const resume = await pauseSweep();
  const nc = new NarrowCapture(NARROW_FS, NARROW_OFFSET, Math.round(NARROW_FS / outRate));
  try {
    const tuned = centerHz - NARROW_OFFSET;
    // the full capture level: weak carriers (a VOR 50 km away) must stand above HackRF's own spurs, and steady
    // signals need no headroom for pulses
    const g = await autoGain(tuned, NARROW_FS);
    const want = Math.round(outRate * seconds);
    let skip = Math.round(NARROW_FS * 0.01) * 2; // the first 10 ms after tuning are unsettled
    let received = 0;
    let done!: () => void;
    const full = new Promise<void>((res) => (done = res));
    await receiveLive(r, tuned, NARROW_FS, g, (d) => {
      if (nc.samples() >= want) return;
      let b = new Uint8Array(d.buffer, d.byteOffset, d.byteLength);
      received += b.length;
      if (skip > 0) {
        const k = Math.min(skip, b.length);
        b = b.subarray(k);
        skip -= k;
      }
      nc.push(b);
      if (nc.samples() >= want) done();
    });
    let seen = 0;
    let timer: ReturnType<typeof setInterval> | undefined;
    const stalled = new Promise<never>((_, reject) => {
      timer = setInterval(() => {
        if (received === seen) reject(new Error("HackRF: no data for 3 s"));
        seen = received;
      }, 3000);
    });
    try {
      await Promise.race([full, r.done(), stalled]);
    } finally {
      clearInterval(timer);
      await r.stop();
    }
    const cs8 = nc.finish();
    post({ type: "capture", id, cs8: cs8.buffer as ArrayBuffer, sampleRate: outRate, centerHz, vga: g.vga, rms: 0 }, [cs8.buffer as ArrayBuffer]);
  } finally {
    nc.free();
    if (resume && lastScan && !hold) await scan(lastScan, true);
  }
}

/** Several seconds of a radar's band, of which only the pulses are kept (dsp/src/radar.rs): what they repeat, and
 *  the turn of its antenna. Tuned to the target itself: the detector takes out the DC spike. */
async function pulseCapture(id: number, centerHz: number, fs: number, seconds: number) {
  if (!radio) throw new Error("HackRF is not open");
  if (inSession()) throw new Error("HackRF is busy listening");
  const r = radio;
  const resume = await pauseSweep();
  const pc = new PulseCapture(fs);
  try {
    // low: the noise a few levels up, so that the beam's pulses, 30 dB over the sidelobes, are not cut off
    const g = await autoGain(centerHz, fs, PULSE_RMS);
    const want = Math.round(fs * seconds);
    let skip = Math.round(fs * 0.01) * 2;
    let received = 0;
    let done!: () => void;
    const full = new Promise<void>((res) => (done = res));
    await receiveLive(r, centerHz, fs, g, (d) => {
      if (pc.samples() >= want) return;
      let b = new Uint8Array(d.buffer, d.byteOffset, d.byteLength);
      received += b.length;
      if (skip > 0) {
        const k = Math.min(skip, b.length);
        b = b.subarray(k);
        skip -= k;
      }
      pc.push(b);
      if (pc.samples() >= want) done();
    });
    let seen = 0;
    let timer: ReturnType<typeof setInterval> | undefined;
    const stalled = new Promise<never>((_, reject) => {
      timer = setInterval(() => {
        if (received === seen) reject(new Error("HackRF: no data for 3 s"));
        seen = received;
      }, 3000);
    });
    try {
      await Promise.race([full, r.done(), stalled]);
    } finally {
      clearInterval(timer);
      await r.stop();
    }
    const bytes = pc.finish();
    post({ type: "capture", id, cs8: bytes.buffer as ArrayBuffer, sampleRate: fs, centerHz, vga: g.vga, rms: 0 }, [bytes.buffer as ArrayBuffer]);
  } finally {
    pc.free();
    if (resume && lastScan && !hold) await scan(lastScan, true);
  }
}

const LISTEN_FS = 2_280_000; // 5 × 456 kHz: integer decimation all the way down to audio
const LISTEN_OFFSET = 300e3; // keep the station away from HackRF's DC spike
const DAB_FS = 2_048_000; // DAB's own rate, tuned to the block centre: its middle carrier is empty anyway

const rds = () => (rdsClient ??= new RdsClient());

async function listen(freqHz: number, settings: ListenSettings, deemphasisUs: number) {
  if (!radio) throw new Error("HackRF is not open");
  // within the band already streaming: only the demodulator changes
  if (listener?.retune(freqHz, settings)) {
    post({ type: "listening", freqHz });
    return;
  }
  await stopListen(false, false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false);
  await stopSonde(false);
  await stopVdl2(false);
  await stopAcars(false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  const dab = settings.mode === "dab";
  const fs = dab ? DAB_FS : LISTEN_FS;
  const center = dab ? freqHz : freqHz - LISTEN_OFFSET;
  const g = await autoGain(center, fs);
  const chain = dab ? new DabChain(fs, center, freqHz, settings, post) : new ListenChain(fs, center, freqHz, settings, deemphasisUs, rds, post);
  listener = chain;
  post({ type: "listening", freqHz });
  await receiveSession("listen", r, center, fs, g, (d) => {
    if (listener === chain) chain.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
  });
}

/** `announce`: tell the UI it ended (not when a new session of the same kind replaces it at once). */
async function stopListen(resume = true, announce = true) {
  if (!listener) return;
  const l = listener;
  listener = null;
  await radio?.stop();
  l.free();
  if (announce) post({ type: "listening", freqHz: null });
  if (resume) await backToSweep();
}

const TRACK_FS = 2_000_000; // Mode S at 2 MS/s, as dump1090
const TRACK_RMS = 6; // mostly noise between frames: leave the pulses 20 dB of headroom

async function track(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false, false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false);
  await stopSonde(false);
  await stopVdl2(false);
  await stopAcars(false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  const g = await autoGain(freqHz, TRACK_FS, TRACK_RMS);
  const t = new AdsbTracker();
  tracker = t;
  let last = performance.now();
  post({ type: "tracking", freqHz });
  await receiveSession("track", r, freqHz, TRACK_FS, g, (d) => {
    if (tracker !== t) return;
    t.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "aircraft", aircraft: t.aircraft(60) as Aircraft[], frames: t.frames(), seconds: t.seconds() });
    }
  });
}

async function stopTrack(resume = true, announce = true) {
  if (!tracker) return;
  const t = tracker;
  tracker = null;
  await radio?.stop();
  t.free();
  if (announce) post({ type: "tracking", freqHz: null });
  if (resume) await backToSweep();
}

const SENSE_FS = 4_000_000; // 868.3 MHz monitor: 866–870 MHz, LoRaWAN's channels and Meshtastic's 869.525 too
const SENSE_OFFSET = 300e3; // keep the devices away from HackRF's DC spike
let ismClient: IsmClient | null = null;
let senseToken: object | null = null;

async function sense(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false, false);
  await stopAprs(false);
  await stopDmr(false);
  await stopSonde(false);
  await stopVdl2(false);
  await stopAcars(false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  ismClient ??= new IsmClient((m) => post({ type: "ismEvents", events: m.events, seconds: m.seconds }));
  const token = {};
  if (wpanRange(freqHz)) {
    senseToken = token;
    post({ type: "sensing", freqHz });
    // on its own: the messages (the one that ends it among them) go on being handled
    void hop(token, wpanStretches(freqHz)).catch((e) => {
      if (senseToken !== token || !radio) return;
      post({ type: "error", message: e instanceof Error ? e.message : String(e) });
      // caught here: a rejected queue would drop every message after it
      queue = queue.then(() => stopSense()).catch((err) => post({ type: "error", message: err instanceof Error ? err.message : String(err) }));
    });
    return;
  }
  const center = freqHz - SENSE_OFFSET;
  const g = await autoGain(center, SENSE_FS, TRACK_RMS);
  ismClient.start(SENSE_FS, SENSE_OFFSET, freqHz);
  senseToken = token;
  post({ type: "sensing", freqHz });
  await receiveSession("sense", r, center, SENSE_FS, g, (d) => {
    if (senseToken !== token) return;
    ismClient!.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
  });
}

const WPAN_FS = 20_000_000;
/** The radio is receiving a stretch, between two searches. */
let stretch: Promise<Uint8Array | null> | null = null;

/** Zigbee and Thread: a stretch of 20 MHz at a time (four channels), searched before the next, because no computer
 *  keeps up with 20 MS/s of it. Their networks say something every few seconds. */
async function hop(token: object, centers: number[]) {
  const t0 = performance.now();
  let failed = 0;
  for (let i = 0; senseToken === token; i++) {
    const center = centers[i % centers.length];
    stretch = (async () => {
      const g = await autoGain(center, WPAN_FS, TRACK_RMS);
      return senseToken === token ? receive(center, WPAN_FS, g, Math.round(WPAN_FS * WPAN_STRETCH_S) * 2) : null;
    })();
    let iq: Uint8Array | null;
    try {
      iq = await stretch;
      failed = 0;
    } catch (e) {
      // a stream that stalled once is worth another try
      if (++failed === 3) throw e;
      continue;
    }
    if (!iq || senseToken !== token) return;
    const atS = (performance.now() - t0) / 1000;
    const events = await ismClient!.wpan(iq, WPAN_FS, center, atS);
    if (senseToken === token) post({ type: "ismEvents", events, seconds: atS });
  }
}

async function stopSense(resume = true, announce = true) {
  if (!senseToken) return;
  senseToken = null;
  // a stretch under way ends by itself in half a second; stopped halfway, it would get in the way of what comes next
  await stretch?.catch(() => {});
  await radio?.stop();
  ismClient?.stop();
  if (announce) post({ type: "sensing", freqHz: null });
  if (resume) await backToSweep();
}

const APRS_FS = 2_000_000;
const APRS_OFFSET = 300e3; // keep the channel away from HackRF's DC spike
let aprs: AprsListener | null = null;

async function startAprs(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false, false);
  await stopDmr(false);
  await stopSonde(false);
  await stopVdl2(false);
  await stopAcars(false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  const center = freqHz - APRS_OFFSET;
  const g = await autoGain(center, APRS_FS, TRACK_RMS);
  const a = new AprsListener(APRS_FS, APRS_OFFSET);
  aprs = a;
  let last = performance.now();
  post({ type: "aprsListening", freqHz });
  await receiveSession("aprs", r, center, APRS_FS, g, (d) => {
    if (aprs !== a) return;
    a.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "aprs", stations: a.stations(86_400) as AprsStation[], log: a.log() as AprsHeard[], packets: a.packets(), seconds: a.seconds() });
    }
  });
}

const DMR_FS = 2_000_000;
const DMR_OFFSET = 300e3;
/** One monitor of digital voice for DMR and the other modes: a card cannot tell beforehand which one it is. */
let dmr: { bursts: DmrListener; voice: VoiceListener } | null = null;

async function startDmr(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false, false);
  await stopSonde(false);
  await stopVdl2(false);
  await stopAcars(false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  const center = freqHz - DMR_OFFSET;
  const g = await autoGain(center, DMR_FS, TRACK_RMS);
  const d = { bursts: new DmrListener(DMR_FS, DMR_OFFSET), voice: new VoiceListener(DMR_FS, DMR_OFFSET) };
  dmr = d;
  let last = performance.now();
  post({ type: "dmrListening", freqHz });
  await receiveSession("dmr", r, center, DMR_FS, g, (b) => {
    if (dmr !== d) return;
    const bytes = new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
    d.bursts.push(bytes);
    d.voice.push(bytes);
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "dmr", summary: d.bursts.summary() as DmrSummary, recent: d.bursts.recent() as DmrBurst[], voice: d.voice.summary() as VoiceReport, seconds: d.bursts.seconds() });
    }
  });
}

const SONDE_FS = 2_000_000;
const SONDE_OFFSET = 300e3;
let sonde: SondeListener | null = null;

async function startSonde(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false);
  await stopSonde(false, false);
  await stopVdl2(false);
  await stopAcars(false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  const center = freqHz - SONDE_OFFSET;
  const g = await autoGain(center, SONDE_FS, TRACK_RMS);
  const s = new SondeListener(SONDE_FS, SONDE_OFFSET);
  sonde = s;
  let last = performance.now();
  post({ type: "sondeListening", freqHz });
  await receiveSession("sonde", r, center, SONDE_FS, g, (b) => {
    if (sonde !== s) return;
    s.push(new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "sondes", sondes: s.sondes() as Sonde[], unnamed: s.unnamed() ?? null, frames: s.frames(), seconds: s.seconds() });
    }
  });
}

// The region's VDL2 channels (136.65–136.975 MHz), all inside one 2 MS/s stream tuned 200 kHz below the lowest
// (off HackRF's DC spike)
const VDL2_FS = 2_000_000;
let vdl2: Vdl2Listener | null = null;

async function startVdl2(channels: number[]) {
  const center = Math.min(...channels) - 200e3;
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false);
  await stopSonde(false);
  await stopVdl2(false, false);
  await stopAcars(false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  // the full capture level: aircraft hundreds of kilometres away arrive a little over the noise
  const g = await autoGain(center, VDL2_FS);
  const v = new Vdl2Listener(VDL2_FS, Float64Array.from(channels, (c) => c - center));
  vdl2 = v;
  let last = performance.now();
  post({ type: "vdl2Listening", on: true });
  await receiveSession("vdl2", r, center, VDL2_FS, g, (b) => {
    if (vdl2 !== v) return;
    v.push(new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "vdl2", summary: v.summary() as Vdl2Summary, seconds: v.seconds() });
    }
  });
}

async function stopVdl2(resume = true, announce = true) {
  if (!vdl2) return;
  const v = vdl2;
  vdl2 = null;
  await radio?.stop();
  v.free();
  if (announce) post({ type: "vdl2Listening", on: false });
  if (resume) await backToSweep();
}

const ACARS_FS = 2_000_000;
let acars: AcarsListener | null = null;

/** ACARS on every channel within 1 MHz of `freqHz`, which has to be on their 25 kHz raster. */
async function startAcars(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false);
  await stopSonde(false);
  await stopVdl2(false);
  await stopAcars(false, false);
  await stopAis(false);
  await pauseSweep();
  const r = radio;
  // the full capture level, as for VDL2
  const g = await autoGain(freqHz, ACARS_FS);
  const a = new AcarsListener(ACARS_FS, freqHz);
  acars = a;
  let last = performance.now();
  post({ type: "acarsListening", freqHz });
  await receiveSession("acars", r, freqHz, ACARS_FS, g, (b) => {
    if (acars !== a) return;
    a.push(new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "acars", summary: a.summary() as AcarsSummary, seconds: a.seconds() });
    }
  });
}

async function stopAcars(resume = true, announce = true) {
  if (!acars) return;
  const a = acars;
  acars = null;
  await radio?.stop();
  a.free();
  if (announce) post({ type: "acarsListening", freqHz: null });
  if (resume) await backToSweep();
}

const AIS_FS = 2_000_000;
const AIS_OFFSET = 300e3; // both channels away from HackRF's DC spike
let ais: AisListener | null = null;

/** AIS on both channels, `freqHz` halfway between them. */
async function startAis(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false);
  await stopSonde(false);
  await stopVdl2(false);
  await stopAcars(false);
  await stopAis(false, false);
  await pauseSweep();
  const r = radio;
  const center = freqHz - AIS_OFFSET;
  // the full capture level: ships beyond the horizon arrive a little over the noise
  const g = await autoGain(center, AIS_FS);
  const a = new AisListener(AIS_FS, center);
  ais = a;
  let last = performance.now();
  post({ type: "aisListening", freqHz });
  await receiveSession("ais", r, center, AIS_FS, g, (b) => {
    if (ais !== a) return;
    a.push(new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "ais", summary: a.summary() as AisSummary, seconds: a.seconds() });
    }
  });
}

async function stopAis(resume = true, announce = true) {
  if (!ais) return;
  const a = ais;
  ais = null;
  await radio?.stop();
  a.free();
  if (announce) post({ type: "aisListening", freqHz: null });
  if (resume) await backToSweep();
}

async function stopSonde(resume = true, announce = true) {
  if (!sonde) return;
  const s = sonde;
  sonde = null;
  await radio?.stop();
  s.free();
  if (announce) post({ type: "sondeListening", freqHz: null });
  if (resume) await backToSweep();
}

async function stopDmr(resume = true, announce = true) {
  if (!dmr) return;
  const d = dmr;
  dmr = null;
  await radio?.stop();
  d.bursts.free();
  d.voice.free();
  if (announce) post({ type: "dmrListening", freqHz: null });
  if (resume) await backToSweep();
}

async function stopAprs(resume = true, announce = true) {
  if (!aprs) return;
  const a = aprs;
  aprs = null;
  await radio?.stop();
  a.free();
  if (announce) post({ type: "aprsListening", freqHz: null });
  if (resume) await backToSweep();
}

// messages are handled one at a time, so a capture never overlaps a restart of the sweep
let queue: Promise<void> = Promise.resolve();

/** Something to do between the messages. */
function enqueue(job: () => Promise<void>) {
  queue = queue.then(job).catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
}

/** Back to the sweep after the captures, if nothing else took the radio. */
async function resumeSweep() {
  if (hold || assembler || !lastScan || !radio || inSession()) return;
  await backToSweep().catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
}

/** The sweep again after a session: afresh if one was asked for meanwhile, else where it left off. */
async function backToSweep() {
  if (!lastScan) return;
  const fresh = deferred;
  deferred = false;
  await scan(lastScan, !fresh);
}

/** The newest gains asked for: a slider being dragged sends many. */
let newestGains: ToRadio | null = null;

/** What ends each kind of session, and what tells the UI that it ended. */
const SESSIONS: Partial<Record<ToRadio["type"], [(resume: boolean, announce: boolean) => Promise<void>, FromRadio]>> = {
  listen: [stopListen, { type: "listening", freqHz: null }],
  track: [stopTrack, { type: "tracking", freqHz: null }],
  sense: [stopSense, { type: "sensing", freqHz: null }],
  aprs: [stopAprs, { type: "aprsListening", freqHz: null }],
  dmr: [stopDmr, { type: "dmrListening", freqHz: null }],
  sonde: [stopSonde, { type: "sondeListening", freqHz: null }],
  vdl2: [stopVdl2, { type: "vdl2Listening", on: false }],
  acars: [stopAcars, { type: "acarsListening", freqHz: null }],
  ais: [stopAis, { type: "aisListening", freqHz: null }],
};

/** The latest session asked for: one that failed to start says so only if no other was asked for after it. */
let newestStart = 0;

/** A session that failed to start (the gain search or the stream): what it took of the radio goes, the UI stops
 *  waiting for it, and the sweep goes on. */
async function failedStart(type: ToRadio["type"]) {
  const s = SESSIONS[type];
  if (!s) return;
  await s[0](false, false).catch(() => {});
  post(s[1]);
  await backToSweep();
}

onmessage = (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  if (m.type === "gains") newestGains = m;
  const start = SESSIONS[m.type] ? ++newestStart : 0;
  queue = queue.then(async () => {
    try {
      if (m.type === "open") await open(m.vendorId, m.productId, m.serial, m.nth);
      else if (m.type === "scan") {
        // a session holds the radio: the sweep waits until it ends, as the UI says, rather than cut it off
        if (inSession()) {
          lastScan = m.settings;
          deferred = true;
        } else await scan(m.settings);
      } else if (m.type === "gains") {
        // captures and listening set their own and come back to these
        if (lastScan) lastScan = { ...lastScan, hackrf: m.hackrf };
        if (assembler && lastScan && m === newestGains) await scan(lastScan, true);
      }
      else if (m.type === "hold") {
        hold = m.on;
        // the captures left the sweep off. A moment later, as what follows may be a stop or a session
        if (!hold) setTimeout(() => (queue = queue.then(resumeSweep)), 50);
      } else if (m.type === "stop") {
        lastScan = null;
        deferred = false;
        hold = false;
        await stopListen(false);
        await stopTrack(false);
        await stopSense(false);
        await stopAprs(false);
        await stopDmr(false);
        await stopSonde(false);
        await stopVdl2(false);
        await stopAcars(false);
        await stopAis(false);
        await pauseSweep();
        post({ type: "stopped" });
      } else if (m.type === "close") {
        await radio?.close();
        radio = null;
        post({ type: "closed" });
      } else if (m.type === "capture") {
        try {
          if (m.pulses) await pulseCapture(m.id, m.centerHz, m.sampleRate, m.seconds);
          else if (m.narrow) await narrowCapture(m.id, m.centerHz, m.sampleRate, m.seconds);
          else await capture(m.id, m.centerHz, m.sampleRate, m.seconds, m.filterHz);
        } catch (err) {
          post({ type: "captureFailed", id: m.id, message: err instanceof Error ? err.message : String(err) });
        }
      } else if (m.type === "listen") await listen(m.freqHz, m.settings, m.deemphasisUs);
      // a stop the store asked for goes unannounced: the store has ended the session already, and a late "ended" would
      // end the next one of the same kind it may have started on this radio meanwhile
      else if (m.type === "stopListen") await stopListen(true, false);
      else if (m.type === "track") await track(m.freqHz);
      else if (m.type === "stopTrack") await stopTrack(true, false);
      else if (m.type === "sense") await sense(m.freqHz);
      else if (m.type === "stopSense") await stopSense(true, false);
      else if (m.type === "aprs") await startAprs(m.freqHz);
      else if (m.type === "stopAprs") await stopAprs(true, false);
      else if (m.type === "dmr") await startDmr(m.freqHz);
      else if (m.type === "stopDmr") await stopDmr(true, false);
      else if (m.type === "sonde") await startSonde(m.freqHz);
      else if (m.type === "stopSonde") await stopSonde(true, false);
      else if (m.type === "vdl2") await startVdl2(m.channels);
      else if (m.type === "stopVdl2") await stopVdl2(true, false);
      else if (m.type === "acars") await startAcars(m.freqHz);
      else if (m.type === "stopAcars") await stopAcars(true, false);
      else if (m.type === "ais") await startAis(m.freqHz);
      else if (m.type === "stopAis") await stopAis(true, false);
    } catch (err) {
      post({ type: "error", message: err instanceof Error ? err.message : String(err) });
      if (start && start === newestStart) await failedStart(m.type).catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
    }
  });
};
