// Development stand-in for the HackRF (open the app with ?demo). It synthesises raw RX_SWEEP blocks, so the
// whole pipeline after USB runs for real: the WASM sweep assembler, the detector, the inventory and the UI.
import init, { FmListener, HackrfSweep, fft_size, sweep_range_mhz, synth_fm } from "../dsp/pkg/eter_dsp.js";
import { SWEEP } from "./hackrf.ts";
import { scope } from "./scope.ts";
import type { FromRadio, RdsStation, ScanSettings, ToRadio } from "./protocol.ts";

type Emitter = {
  mhz: number;
  widthKhz: number;
  db: number;
  /** Chance of being on in a given sweep. */
  duty: number;
};

// a plausible Polish suburb
const SCENE: Emitter[] = [
  ...[88.4, 89.9, 91.5, 93.7, 96.0, 98.8, 101.3, 102.3, 104.5, 106.8].map((mhz, i) => ({
    mhz,
    widthKhz: 180,
    db: 34 - (i % 4) * 5,
    duty: 1,
  })),
  { mhz: 127.6, widthKhz: 10, db: 22, duty: 0.35 },
  { mhz: 131.725, widthKhz: 10, db: 20, duty: 0.2 },
  { mhz: 223.936, widthKhz: 1536, db: 24, duty: 1 },
  { mhz: 229.072, widthKhz: 1536, db: 20, duty: 1 },
  { mhz: 425.5, widthKhz: 25, db: 26, duty: 1 },
  { mhz: 425.0125, widthKhz: 25, db: 28, duty: 1 },
  { mhz: 433.92, widthKhz: 150, db: 30, duty: 0.12 },
  { mhz: 446.09375, widthKhz: 12, db: 30, duty: 0.25 },
  { mhz: 554, widthKhz: 7600, db: 26, duty: 1 },
  { mhz: 626, widthKhz: 7600, db: 22, duty: 1 },
  { mhz: 801, widthKhz: 9000, db: 30, duty: 1 },
  { mhz: 811, widthKhz: 9000, db: 26, duty: 1 },
  { mhz: 868.3, widthKhz: 200, db: 24, duty: 0.06 },
  { mhz: 869.525, widthKhz: 250, db: 22, duty: 0.04 },
  { mhz: 942.6, widthKhz: 4500, db: 28, duty: 1 },
  { mhz: 1090, widthKhz: 1200, db: 18, duty: 0.3 },
  { mhz: 1200, widthKhz: 1, db: 20, duty: 1 }, // HackRF clock harmonic
  { mhz: 1842.5, widthKhz: 14000, db: 26, duty: 1 },
  { mhz: 1899.4, widthKhz: 1100, db: 24, duty: 0.8 },
  { mhz: 2437, widthKhz: 18000, db: 36, duty: 0.6 },
  { mhz: 2462, widthKhz: 18000, db: 28, duty: 0.4 },
  { mhz: 2654, widthKhz: 18000, db: 22, duty: 1 },
  { mhz: 3650, widthKhz: 18000, db: 16, duty: 1 },
  { mhz: 5180, widthKhz: 18000, db: 24, duty: 0.5 },
];

const ready = init();
let timer: ReturnType<typeof setInterval> | null = null;
const rand = Math.random;
const gauss = () => Math.sqrt(-2 * Math.log(rand() + 1e-12)) * Math.cos(2 * Math.PI * rand());

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

/** One RX_SWEEP block: header + n samples at the end (all the assembler reads). */
function block(stepHz: number, n: number, on: Emitter[]): Uint8Array {
  const b = new Uint8Array(SWEEP.bytesPerStep);
  b[0] = 0x7f;
  b[1] = 0x7f;
  new DataView(b.buffer).setBigUint64(2, BigInt(stepHz), true);
  const lo = stepHz + SWEEP.offsetHz;
  const fs = SWEEP.sampleRate;
  const re = new Float32Array(n);
  const im = new Float32Array(n);
  for (let k = 0; k < n; k++) {
    re[k] = gauss() * 1.6;
    im[k] = gauss() * 1.6;
  }
  for (const e of on) {
    const f = e.mhz * 1e6;
    const w = Math.max(e.widthKhz * 1e3, 1);
    if (Math.abs(f - lo) - w / 2 > fs / 2) continue;
    // band-limited noise as a comb of tones with random phases, about two per FFT bin; `db` is the level above
    // the noise in each bin (Hann: coherent gain 0.5, noise gain 0.375 / n)
    const tones = Math.max(1, Math.round(w / (fs / n / 2)));
    const amp = 1.6 * Math.sqrt((0.75 * 10 ** (e.db / 10)) / n);
    for (let t = 0; t < tones; t++) {
      const df = (f - w / 2 + (w * (t + 0.5)) / tones - lo) / fs;
      if (Math.abs(df) >= 0.5) continue;
      const ph = rand() * 2 * Math.PI;
      for (let k = 0; k < n; k++) {
        const a = 2 * Math.PI * df * k + ph;
        re[k] += amp * Math.cos(a);
        im[k] += amp * Math.sin(a);
      }
    }
  }
  const off = SWEEP.bytesPerStep - 2 * n;
  const clip = (v: number) => (Math.max(-127, Math.min(127, Math.round(v))) + 256) % 256;
  for (let k = 0; k < n; k++) {
    b[off + 2 * k] = clip(re[k]);
    b[off + 2 * k + 1] = clip(im[k]);
  }
  return b;
}

let lastScan: ScanSettings | null = null;
let listenTimer: ReturnType<typeof setInterval> | null = null;

/** Broadcast FM stations of the scene (the only ones the demo can synthesise as IQ). */
const fmStations = () => SCENE.map((e, i) => ({ e, i })).filter(({ e }) => e.widthKhz === 180);

/** A capture: synthetic FM with RDS for the scene's stations in band, noise for everything else. */
function capture(id: number, centerHz: number, fs: number, seconds: number) {
  const inBand = fmStations().filter(({ e }) => Math.abs(e.mhz * 1e6 - centerHz) < fs / 2 - 150e3);
  const cs8 = synth_fm(
    fs,
    seconds,
    Float64Array.from(inBand, ({ e }) => e.mhz * 1e6 - centerHz),
    Uint32Array.from(inBand, ({ i }) => i),
    id,
  );
  post({ type: "capture", id, cs8: cs8.buffer as ArrayBuffer, sampleRate: fs, centerHz, vga: 30, rms: 20 }, [cs8.buffer as ArrayBuffer]);
}

function listen(freqHz: number, deemphasisUs: number) {
  stopListen(false);
  if (timer) clearInterval(timer);
  timer = null;
  const fs = 2_280_000;
  const nearest = fmStations().sort((a, b) => Math.abs(a.e.mhz * 1e6 - freqHz) - Math.abs(b.e.mhz * 1e6 - freqHz))[0];
  // 4 s of the station at +300 kHz, played in a loop at real-time pace
  const buf = synth_fm(fs, 4, Float64Array.from([300e3]), Uint32Array.from([nearest.i]), 7);
  const l = new FmListener(fs, 300e3, deemphasisUs);
  const chunk = 262_144;
  let pos = 0;
  let pending: Float32Array[] = [];
  let lastRds = performance.now();
  post({ type: "listening", freqHz });
  listenTimer = setInterval(() => {
    const end = Math.min(pos + chunk, buf.length);
    const a = l.push(buf.subarray(pos, end));
    pos = end >= buf.length ? 0 : end;
    pending.push(a);
    const total = pending.reduce((n, p) => n + p.length, 0);
    if (total >= l.audio_rate() * 0.1) {
      const out = new Float32Array(total);
      let o = 0;
      for (const p of pending) {
        out.set(p, o);
        o += p.length;
      }
      pending = [];
      post({ type: "audio", samples: out, rate: l.audio_rate() }, [out.buffer]);
    }
    if (performance.now() - lastRds > 2000) {
      lastRds = performance.now();
      post({ type: "listenRds", station: l.rds() as RdsStation | null, powerDb: l.power_db() });
    }
  }, (chunk / 2 / fs) * 1000);
}

function stopListen(resume = true) {
  if (!listenTimer) return;
  clearInterval(listenTimer);
  listenTimer = null;
  post({ type: "listening", freqHz: null });
  if (resume && lastScan) void scan(lastScan, true);
}

async function scan(s: ScanSettings, resume = false) {
  await ready;
  lastScan = s;
  if (timer) clearInterval(timer);
  const [lo, hi] = sweep_range_mhz(Math.max(1, Math.floor(s.loMhz)), Math.min(6000, Math.ceil(s.hiMhz)), 20);
  const n = fft_size(SWEEP.sampleRate, s.binHz);
  const asm = new HackrfSweep(lo, hi, n, SWEEP.sampleRate);
  if (!resume) post({ type: "grid", grid: { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() } });
  let sweep = 0;
  let last = performance.now();
  const steps: number[] = [];
  for (let f = lo * 1e6; f < hi * 1e6; f += SWEEP.stepHz) steps.push(f, f + SWEEP.stepHz / 4);
  const once = () => {
    const on = SCENE.filter((e) => rand() < e.duty);
    for (const f of [...steps, lo * 1e6]) asm.push(block(f, n, on));
    const row = asm.take_row();
    if (!row) return;
    const now = performance.now();
    post({ type: "row", row, partial: false, sweep: ++sweep, sweepMs: now - last, mbps: 0 }, [row.buffer]);
    last = now;
  };
  once();
  timer = setInterval(once, 750);
}

onmessage = async (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  if (m.type === "open") {
    await ready;
    post({ type: "opened", name: "HackRF (demo)", detail: "dane syntetyczne", minHz: 1e6, maxHz: 6000e6 });
  } else if (m.type === "scan") await scan(m.settings);
  else if (m.type === "capture") capture(m.id, m.centerHz, m.sampleRate, m.seconds);
  else if (m.type === "listen") listen(m.freqHz, m.deemphasisUs);
  else if (m.type === "stopListen") stopListen();
  else if (m.type === "stop" || m.type === "close") {
    stopListen(false);
    lastScan = null;
    if (timer) clearInterval(timer);
    timer = null;
    post({ type: m.type === "stop" ? "stopped" : "closed" });
  }
};
