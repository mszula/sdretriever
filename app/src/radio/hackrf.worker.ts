// Owns the HackRF: WebUSB transfers, sweep assembly, IQ captures, FM listening and aircraft tracking (Rust/WASM)
// run here, off the UI thread. The radio does one thing at a time; captures, listening and tracking pause the sweep.
import init, { AdsbTracker, AmListener, FmListener, HackrfSweep, fft_size, sweep_range_mhz } from "../dsp/pkg/eter_dsp.js";
import { HackRF, SWEEP } from "./hackrf.ts";
import { IsmClient } from "./ism-client.ts";
import { RdsClient } from "./rds-client.ts";
import { scope } from "./scope.ts";
import { findDevice, type Aircraft, type FromRadio, type ScanSettings, type ToRadio } from "./protocol.ts";

const ready = init();
let radio: HackRF | null = null;
let assembler: HackrfSweep | null = null;
let asmKey = "";
let sweep = 0;
/** The sweep to come back to after a capture or listening. */
let lastScan: ScanSettings | null = null;
let listener: FmListener | AmListener | null = null;
let tracker: AdsbTracker | null = null;
/** VGA that gave a good level last time, per 10 MHz, so captures start close to the right gain. */
const vgaMemory = new Map<number, number>();

const LNA = 40;
const TARGET_RMS = 20; // int8 levels: enough above quantisation, far from clipping (see skany/korpus)

let rdsClient: RdsClient | null = null;

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

async function open(vendorId: number, productId: number, serial: string) {
  await ready;
  radio = await HackRF.open(await findDevice(vendorId, productId, serial));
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
  if (!resume && !sameGrid) post({ type: "grid", grid: { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() } });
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
async function receive(centerHz: number, fs: number, vga: number, bytes: number): Promise<Uint8Array> {
  const r = radio!;
  const out = new Uint8Array(bytes);
  let filled = 0;
  let done!: () => void;
  const full = new Promise<void>((res) => (done = res));
  await r.startReceive(centerHz, fs, { lna: LNA, vga, amp: false }, (d) => {
    if (filled >= bytes) return;
    const chunk = new Uint8Array(d.buffer, d.byteOffset, Math.min(d.byteLength, bytes - filled));
    out.set(chunk, filled);
    filled += chunk.length;
    if (filled >= bytes) done();
  });
  await Promise.race([full, r.done()]);
  await r.stop();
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

async function capture(id: number, centerHz: number, fs: number, seconds: number) {
  if (!radio) throw new Error("HackRF is not open");
  if (listener || tracker || senseToken) throw new Error("HackRF is busy listening");
  const resume = await pauseSweep();
  try {
    const vga = await autoGain(centerHz, fs);
    const settle = Math.round(fs * 0.01) * 2;
    const iq = await receive(centerHz, fs, vga, settle + Math.round(fs * seconds) * 2);
    const body = iq.slice(settle);
    const { rms } = level(body, 0);
    post({ type: "capture", id, cs8: body.buffer, sampleRate: fs, centerHz, vga, rms }, [body.buffer]);
  } finally {
    if (resume && lastScan) await scan(lastScan, true);
  }
}

const LISTEN_FS = 2_280_000; // 5 × 456 kHz: integer decimation all the way down to audio
const LISTEN_OFFSET = 300e3; // keep the station away from HackRF's DC spike

async function listen(freqHz: number, mode: "fm" | "am", deemphasisUs: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false, false);
  await stopTrack(false);
  await stopSense(false);
  await pauseSweep();
  const r = radio;
  const center = freqHz - LISTEN_OFFSET;
  const vga = await autoGain(center, LISTEN_FS);
  const l = mode === "am" ? new AmListener(LISTEN_FS, LISTEN_OFFSET) : new FmListener(LISTEN_FS, LISTEN_OFFSET, deemphasisUs);
  listener = l;
  const rate = l.audio_rate();
  if (l instanceof FmListener) {
    rdsClient ??= new RdsClient();
    rdsClient.start(l.mpx_rate());
  }
  let pending: Float32Array[] = [];
  let pendingLen = 0;
  let lastRds = performance.now();
  post({ type: "listening", freqHz });
  await r.startReceive(center, LISTEN_FS, { lna: LNA, vga, amp: false }, (d) => {
    if (listener !== l) return;
    const a = l.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
    if (l instanceof FmListener) rdsClient?.push(l.take_mpx());
    pending.push(a);
    pendingLen += a.length;
    if (pendingLen >= rate * 0.1) {
      const out = new Float32Array(pendingLen);
      let o = 0;
      for (const p of pending) {
        out.set(p, o);
        o += p.length;
      }
      pending = [];
      pendingLen = 0;
      post({ type: "audio", samples: out, rate }, [out.buffer]);
    }
    const now = performance.now();
    if (now - lastRds > 2000) {
      lastRds = now;
      post({ type: "listenRds", station: l instanceof FmListener ? (rdsClient?.station ?? null) : null, powerDb: l.power_db() });
    }
  });
}

/** `announce`: tell the UI it ended (not when a new session of the same kind replaces it at once). */
async function stopListen(resume = true, announce = true) {
  if (!listener) return;
  const l = listener;
  listener = null;
  await radio?.stop();
  rdsClient?.stop();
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
  await pauseSweep();
  const r = radio;
  const vga = await autoGain(freqHz, TRACK_FS, TRACK_RMS);
  const t = new AdsbTracker();
  tracker = t;
  let last = performance.now();
  post({ type: "tracking", freqHz });
  await r.startReceive(freqHz, TRACK_FS, { lna: LNA, vga, amp: false }, (d) => {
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

const SENSE_FS = 2_000_000;
const SENSE_OFFSET = 300e3; // keep the devices away from HackRF's DC spike
let ismClient: IsmClient | null = null;
let senseToken: object | null = null;

async function sense(freqHz: number) {
  if (!radio) throw new Error("HackRF is not open");
  await stopListen(false);
  await stopTrack(false);
  await stopSense(false, false);
  await pauseSweep();
  const r = radio;
  const center = freqHz - SENSE_OFFSET;
  const vga = await autoGain(center, SENSE_FS, TRACK_RMS);
  ismClient ??= new IsmClient((m) => post({ type: "ismEvents", events: m.events, seconds: m.seconds }));
  ismClient.start(SENSE_FS, SENSE_OFFSET, freqHz);
  const token = {};
  senseToken = token;
  post({ type: "sensing", freqHz });
  await r.startReceive(center, SENSE_FS, { lna: LNA, vga, amp: false }, (d) => {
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

// messages are handled one at a time, so a capture never overlaps a restart of the sweep
let queue: Promise<void> = Promise.resolve();

onmessage = (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  queue = queue.then(async () => {
    try {
      if (m.type === "open") await open(m.vendorId, m.productId, m.serial);
      else if (m.type === "scan") await scan(m.settings);
      else if (m.type === "gains") {
        // on the fly while sweeping; captures and listening set their own and come back to these
        if (lastScan) lastScan = { ...lastScan, hackrf: m.hackrf };
        if (assembler && radio) await radio.setGains(m.hackrf);
      }
      else if (m.type === "stop") {
        lastScan = null;
        await stopListen(false);
        await stopTrack(false);
        await stopSense(false);
        await pauseSweep();
        post({ type: "stopped" });
      } else if (m.type === "close") {
        await radio?.close();
        radio = null;
        post({ type: "closed" });
      } else if (m.type === "capture") {
        try {
          await capture(m.id, m.centerHz, m.sampleRate, m.seconds);
        } catch (err) {
          post({ type: "captureFailed", id: m.id, message: err instanceof Error ? err.message : String(err) });
        }
      } else if (m.type === "listen") await listen(m.freqHz, m.mode, m.deemphasisUs);
      else if (m.type === "stopListen") await stopListen();
      else if (m.type === "track") await track(m.freqHz);
      else if (m.type === "stopTrack") await stopTrack();
      else if (m.type === "sense") await sense(m.freqHz);
      else if (m.type === "stopSense") await stopSense();
    } catch (err) {
      post({ type: "error", message: err instanceof Error ? err.message : String(err) });
    }
  });
};
