// Owns the HackRF: WebUSB transfers, sweep assembly, IQ captures, FM listening and aircraft tracking (Rust/WASM)
// run here, off the UI thread. The radio does one thing at a time; captures, listening and tracking pause the sweep.
import init, { AdsbTracker, AprsListener, DmrListener, HackrfSweep, NarrowCapture, SondeListener, Vdl2Listener, fft_size, sweep_range_mhz } from "../dsp/pkg/eter_dsp.js";
import { HackRF, SWEEP, type Gains } from "./hackrf.ts";
import { DabChain } from "./dab-chain.ts";
import { IsmClient } from "./ism-client.ts";
import { ListenChain } from "./listen-chain.ts";
import { LiveSpectrum } from "./live.ts";
import { RdsClient } from "./rds-client.ts";
import { scope } from "./scope.ts";
import { findDevice, openRetrying, type Aircraft, type AprsHeard, type AprsStation, type DmrBurst, type DmrSummary, type Sonde, type Vdl2Summary, type FromRadio, type ListenSettings, type ScanSettings, type ToRadio } from "./protocol.ts";

const ready = init();
let radio: HackRF | null = null;
let assembler: HackrfSweep | null = null;
let asmKey = "";
let sweep = 0;
/** The sweep to come back to after a capture or listening. */
let lastScan: ScanSettings | null = null;
/** Recognition goes through its list: no sweeping between its captures. */
let hold = false;
let listener: ListenChain | DabChain | null = null;
let tracker: AdsbTracker | null = null;
/** VGA that gave a good level last time, per 10 MHz, so captures start close to the right gain. */
const vgaMemory = new Map<number, number>();

const LNA = 40;
const TARGET_RMS = 20; // int8 levels: enough above quantisation, far from clipping (see skany/korpus)

let rdsClient: RdsClient | null = null;

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

/** What the radio receives outside the sweep, for the map and the waterfall (on the sweep's grid). */
const live = new LiveSpectrum(post);
/** HackRF's front-end amplifier, dB. */
const AMP_DB = 11;

/** `r.startReceive` with what comes in also going to the map and the waterfall, on the sweep's scale. */
function receiveLive(r: HackRF, centerHz: number, fs: number, g: Gains, onData: (d: DataView) => void, filterHz?: number) {
  const sw = lastScan?.hackrf;
  const offset = sw ? g.lna + g.vga + (g.amp ? AMP_DB : 0) - (sw.lna + sw.vga + (sw.amp ? AMP_DB : 0)) : 0;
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
  const sameGrid = assembler !== null && asmKey === `${lo}|${hi}|${s.binHz}`;
  asmKey = `${lo}|${hi}|${s.binHz}`;
  assembler?.free();
  const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, s.binHz), SWEEP.sampleRate);
  assembler = asm;
  const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
  if (!resume && !sameGrid) post({ type: "grid", grid });
  live.setGrid(grid);
  let lastT = performance.now();
  let lastBytes = 0;
  let lastRow: Float32Array | null = null;
  await r.startSweep(ranges, s.hackrf, (d) => {
    if (assembler !== asm) return;
    if (asm.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength)) === 0) return;
    const row = asm.take_row();
    if (!row) return;
    if (ranges.length > 1) lastRow = fillGaps(row, lastRow);
    const now = performance.now();
    const mbps = (r.bytes - lastBytes) / (now - lastT) / 1000;
    post({ type: "row", row, partial: false, sweep: ++sweep, sweepMs: now - lastT, mbps }, [row.buffer]);
    lastT = now;
    lastBytes = r.bytes;
  });
  r.done().catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
}

const STEP_MHZ = 20;
const MAX_RANGES = 10; // what HackRF's sweep mode takes

/** lo..hi in 20 MHz steps, leaving out steps that lie wholly in a skipped band or (with a focus) touch none of
 *  the focus bands. The first step always stays: the assembler starts a new row when the sweep comes back to it. */
function sweepRanges(lo: number, hi: number, skip: [number, number][], focus: [number, number][]): [number, number][] {
  const out: [number, number][] = [];
  for (let f = lo; f < hi; f += STEP_MHZ) {
    const outside = focus.length > 0 && !focus.some(([a, b]) => f < b && f + STEP_MHZ > a);
    const skipped = f > lo && (outside || skip.some(([a, b]) => f >= a && f + STEP_MHZ <= b));
    if (skipped) continue;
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
  return out.length ? out : [[lo, hi]];
}

/** Bins of skipped bands keep the last spectrum seen there (or the row's median before any): the detector needs
 *  whole rows. Returns a copy for next time. */
function fillGaps(row: Float32Array, last: Float32Array | null): Float32Array {
  const finite = row.filter((v) => !Number.isNaN(v)).sort();
  const median = finite.length ? finite[finite.length >> 1] : 0;
  for (let i = 0; i < row.length; i++) {
    if (Number.isNaN(row[i])) row[i] = last && last.length === row.length && !Number.isNaN(last[i]) ? last[i] : median;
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
async function receive(centerHz: number, fs: number, vga: number, bytes: number, lna = LNA, filterHz?: number): Promise<Uint8Array> {
  const r = radio!;
  const out = new Uint8Array(bytes);
  let filled = 0;
  let done!: () => void;
  const full = new Promise<void>((res) => (done = res));
  await receiveLive(r, centerHz, fs, { lna, vga, amp: false }, (d) => {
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

/** A few short test receptions to set VGA so the converter sees ~`target` RMS without clipping. */
async function autoGain(centerHz: number, fs: number, target = TARGET_RMS): Promise<number> {
  const key = Math.round(centerHz / 10e6);
  let vga = vgaMemory.get(key) ?? 30;
  for (let i = 0; i < 3; i++) {
    const probe = await receive(centerHz, fs, vga, Math.round(fs * 0.03) * 2);
    const { rms, clip } = level(probe, Math.round(fs * 0.01) * 2); // the first 10 ms after tuning are unsettled
    let next = vga + 20 * Math.log10(target / Math.max(rms, 0.5));
    if (clip > 0.002) next = Math.min(next, vga - 6);
    next = Math.max(0, Math.min(62, Math.round(next / 2) * 2));
    if (Math.abs(next - vga) < 3) break;
    vga = next;
  }
  vgaMemory.set(key, vga);
  return vga;
}

/** Highest LNA + VGA that did not clip, per 10 MHz: strong bursts (a Wi-Fi router next door, 3% of the time) slip
 *  past autoGain's short probes, which then set the gain for the noise between them. */
const gainCeiling = new Map<number, number>();

/** A total gain as LNA (8 dB steps, kept high for the noise figure) and VGA (2 dB steps). */
function splitGain(total: number): { lna: number; vga: number } {
  const lna = Math.max(0, Math.min(LNA, Math.floor(total / 8) * 8));
  return { lna, vga: Math.max(0, Math.min(62, Math.floor((total - lna) / 2) * 2)) };
}

const inSession = () => !!(listener || tracker || senseToken || aprs || dmr || sonde || vdl2);

async function capture(id: number, centerHz: number, fs: number, seconds: number, filterHz?: number) {
  if (!radio) throw new Error("HackRF is not open");
  if (inSession()) throw new Error("HackRF is busy listening");
  const resume = await pauseSweep();
  try {
    const key = Math.round(centerHz / 10e6);
    let { lna, vga } = splitGain(Math.min(LNA + (await autoGain(centerHz, fs)), gainCeiling.get(key) ?? Infinity));
    const settle = Math.round(fs * 0.01) * 2;
    for (let tries = 0; ; tries++) {
      const iq = await receive(centerHz, fs, vga, settle + Math.round(fs * seconds) * 2, lna, filterHz);
      const body = iq.slice(settle);
      const { rms, clip } = level(body, 0);
      // clipped: once more with less gain, by how much it clipped
      if (clip > 0.005 && tries < 3 && lna + vga > 0) {
        const total = Math.max(0, lna + vga - (clip > 0.2 ? 30 : clip > 0.02 ? 20 : 12));
        gainCeiling.set(key, total);
        ({ lna, vga } = splitGain(total));
        continue;
      }
      post({ type: "capture", id, cs8: body.buffer, sampleRate: fs, centerHz, vga, rms }, [body.buffer]);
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
    const vga = await autoGain(tuned, NARROW_FS);
    const want = Math.round(outRate * seconds);
    let skip = Math.round(NARROW_FS * 0.01) * 2; // the first 10 ms after tuning are unsettled
    let received = 0;
    let done!: () => void;
    const full = new Promise<void>((res) => (done = res));
    await receiveLive(r, tuned, NARROW_FS, { lna: LNA, vga, amp: false }, (d) => {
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
    post({ type: "capture", id, cs8: cs8.buffer as ArrayBuffer, sampleRate: outRate, centerHz, vga, rms: 0 }, [cs8.buffer as ArrayBuffer]);
  } finally {
    nc.free();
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
  await pauseSweep();
  const r = radio;
  const dab = settings.mode === "dab";
  const fs = dab ? DAB_FS : LISTEN_FS;
  const center = dab ? freqHz : freqHz - LISTEN_OFFSET;
  const vga = await autoGain(center, fs);
  const chain = dab ? new DabChain(fs, center, freqHz, settings, post) : new ListenChain(fs, center, freqHz, settings, deemphasisUs, rds, post);
  listener = chain;
  post({ type: "listening", freqHz });
  await receiveLive(r, center, fs, { lna: LNA, vga, amp: false }, (d) => {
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
  if (resume && lastScan) await scan(lastScan, true);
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
  await pauseSweep();
  const r = radio;
  const vga = await autoGain(freqHz, TRACK_FS, TRACK_RMS);
  const t = new AdsbTracker();
  tracker = t;
  let last = performance.now();
  post({ type: "tracking", freqHz });
  await receiveLive(r, freqHz, TRACK_FS, { lna: LNA, vga, amp: false }, (d) => {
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
  if (resume && lastScan) await scan(lastScan, true);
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
  await pauseSweep();
  const r = radio;
  const center = freqHz - SENSE_OFFSET;
  const vga = await autoGain(center, SENSE_FS, TRACK_RMS);
  ismClient ??= new IsmClient((m) => post({ type: "ismEvents", events: m.events, seconds: m.seconds }));
  ismClient.start(SENSE_FS, SENSE_OFFSET, freqHz);
  const token = {};
  senseToken = token;
  post({ type: "sensing", freqHz });
  await receiveLive(r, center, SENSE_FS, { lna: LNA, vga, amp: false }, (d) => {
    if (senseToken !== token) return;
    ismClient!.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
  });
}

async function stopSense(resume = true, announce = true) {
  if (!senseToken) return;
  senseToken = null;
  await radio?.stop();
  ismClient?.stop();
  if (announce) post({ type: "sensing", freqHz: null });
  if (resume && lastScan) await scan(lastScan, true);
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
  await pauseSweep();
  const r = radio;
  const center = freqHz - APRS_OFFSET;
  const vga = await autoGain(center, APRS_FS, TRACK_RMS);
  const a = new AprsListener(APRS_FS, APRS_OFFSET);
  aprs = a;
  let last = performance.now();
  post({ type: "aprsListening", freqHz });
  await receiveLive(r, center, APRS_FS, { lna: LNA, vga, amp: false }, (d) => {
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
let dmr: DmrListener | null = null;

async function startDmr(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false);
  await stopAprs(false);
  await stopDmr(false, false);
  await stopSonde(false);
  await stopVdl2(false);
  await pauseSweep();
  const r = radio;
  const center = freqHz - DMR_OFFSET;
  const vga = await autoGain(center, DMR_FS, TRACK_RMS);
  const d = new DmrListener(DMR_FS, DMR_OFFSET);
  dmr = d;
  let last = performance.now();
  post({ type: "dmrListening", freqHz });
  await receiveLive(r, center, DMR_FS, { lna: LNA, vga, amp: false }, (b) => {
    if (dmr !== d) return;
    d.push(new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "dmr", summary: d.summary() as DmrSummary, recent: d.recent() as DmrBurst[], seconds: d.seconds() });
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
  await pauseSweep();
  const r = radio;
  const center = freqHz - SONDE_OFFSET;
  const vga = await autoGain(center, SONDE_FS, TRACK_RMS);
  const s = new SondeListener(SONDE_FS, SONDE_OFFSET);
  sonde = s;
  let last = performance.now();
  post({ type: "sondeListening", freqHz });
  await receiveLive(r, center, SONDE_FS, { lna: LNA, vga, amp: false }, (b) => {
    if (sonde !== s) return;
    s.push(new Uint8Array(b.buffer, b.byteOffset, b.byteLength));
    const now = performance.now();
    if (now - last >= 1000) {
      last = now;
      post({ type: "sondes", sondes: s.sondes() as Sonde[], frames: s.frames(), seconds: s.seconds() });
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
  await pauseSweep();
  const r = radio;
  // the full capture level: aircraft hundreds of kilometres away arrive a little over the noise
  const vga = await autoGain(center, VDL2_FS);
  const v = new Vdl2Listener(VDL2_FS, Float64Array.from(channels, (c) => c - center));
  vdl2 = v;
  let last = performance.now();
  post({ type: "vdl2Listening", on: true });
  await receiveLive(r, center, VDL2_FS, { lna: LNA, vga, amp: false }, (b) => {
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
  if (resume && lastScan) await scan(lastScan, true);
}

async function stopSonde(resume = true, announce = true) {
  if (!sonde) return;
  const s = sonde;
  sonde = null;
  await radio?.stop();
  s.free();
  if (announce) post({ type: "sondeListening", freqHz: null });
  if (resume && lastScan) await scan(lastScan, true);
}

async function stopDmr(resume = true, announce = true) {
  if (!dmr) return;
  const d = dmr;
  dmr = null;
  await radio?.stop();
  d.free();
  if (announce) post({ type: "dmrListening", freqHz: null });
  if (resume && lastScan) await scan(lastScan, true);
}

async function stopAprs(resume = true, announce = true) {
  if (!aprs) return;
  const a = aprs;
  aprs = null;
  await radio?.stop();
  a.free();
  if (announce) post({ type: "aprsListening", freqHz: null });
  if (resume && lastScan) await scan(lastScan, true);
}

// messages are handled one at a time, so a capture never overlaps a restart of the sweep
let queue: Promise<void> = Promise.resolve();

/** Back to the sweep after the captures, if nothing else took the radio. */
async function resumeSweep() {
  if (hold || assembler || !lastScan || !radio || inSession()) return;
  await scan(lastScan, true).catch((e) => post({ type: "error", message: `HackRF: ${e?.message ?? e}` }));
}

onmessage = (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  queue = queue.then(async () => {
    try {
      if (m.type === "open") await open(m.vendorId, m.productId, m.serial, m.nth);
      else if (m.type === "scan") await scan(m.settings);
      else if (m.type === "gains") {
        // on the fly while sweeping; captures and listening set their own and come back to these
        if (lastScan) lastScan = { ...lastScan, hackrf: m.hackrf };
        if (assembler && radio) await radio.setGains(m.hackrf);
      }
      else if (m.type === "hold") {
        hold = m.on;
        // the captures left the sweep off. A moment later, as what follows may be a stop or a session
        if (!hold) setTimeout(() => (queue = queue.then(resumeSweep)), 50);
      } else if (m.type === "stop") {
        lastScan = null;
        hold = false;
        await stopListen(false);
        await stopTrack(false);
        await stopSense(false);
        await stopAprs(false);
        await stopDmr(false);
        await stopSonde(false);
        await stopVdl2(false);
        await pauseSweep();
        post({ type: "stopped" });
      } else if (m.type === "close") {
        await radio?.close();
        radio = null;
        post({ type: "closed" });
      } else if (m.type === "capture") {
        try {
          if (m.narrow) await narrowCapture(m.id, m.centerHz, m.sampleRate, m.seconds);
          else await capture(m.id, m.centerHz, m.sampleRate, m.seconds, m.filterHz);
        } catch (err) {
          post({ type: "captureFailed", id: m.id, message: err instanceof Error ? err.message : String(err) });
        }
      } else if (m.type === "listen") await listen(m.freqHz, m.settings, m.deemphasisUs);
      else if (m.type === "stopListen") await stopListen();
      else if (m.type === "track") await track(m.freqHz);
      else if (m.type === "stopTrack") await stopTrack();
      else if (m.type === "sense") await sense(m.freqHz);
      else if (m.type === "stopSense") await stopSense();
      else if (m.type === "aprs") await startAprs(m.freqHz);
      else if (m.type === "stopAprs") await stopAprs();
      else if (m.type === "dmr") await startDmr(m.freqHz);
      else if (m.type === "stopDmr") await stopDmr();
      else if (m.type === "sonde") await startSonde(m.freqHz);
      else if (m.type === "stopSonde") await stopSonde();
      else if (m.type === "vdl2") await startVdl2(m.channels);
      else if (m.type === "stopVdl2") await stopVdl2();
    } catch (err) {
      post({ type: "error", message: err instanceof Error ? err.message : String(err) });
    }
  });
};
