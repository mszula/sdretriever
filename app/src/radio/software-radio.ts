// Runs one radio that has no hardware sweep, whichever it is (tuner.ts is what it needs of it): the sweep retunes step
// by step and builds rows in Rust/WASM. The radio does one thing at a time: a loop takes the next piece of work each
// round (a capture for recognition, listening, a decoder session, or one step of the sweep), so the sweep stops where
// it is for the others and carries on from the same step afterwards.
import init, { NarrowCapture, PulseCapture, RtlSweep } from "../dsp/pkg/sdretriever_dsp.js";
import { DabChain } from "./dab-chain.ts";
import { ListenChain } from "./listen-chain.ts";
import { LiveSpectrum } from "./live.ts";
import { findDevice, openRetrying, type FromRadio, type ListenSettings, type ScanSettings, type ToRadio } from "./protocol.ts";
import { RdsClient } from "./rds-client.ts";
import { scope } from "./scope.ts";
import { Ism, sessionFor, STOPS, type Session } from "./sessions.ts";
import { aside, inGap, type Range } from "./spec.ts";
import { deadline, level, STEP_TIMEOUT_MS, Stalled, type Band, type SoftwareRadio, type Tuner } from "./tuner.ts";
import { PULSE_RMS, TARGET_RMS, TunerGain } from "./tuner-gain.ts";

const PREVIEW_MS = 500;
const OPEN_TIMEOUT_MS = 6000; // init and tuner calibration, a few hundred transfers
/** Bins of the grid that spectra land on before any sweep. */
const LIVE_BIN_HZ = 25_000;
const DAB_FS = 2_048_000; // DAB's own rate: 2048 samples a symbol
/** A sweep that keeps failing is tried again after these pauses, with the radio reopened, before it gives up: a radio
 *  that a hub or the computer's power saving cut off for a while comes back. */
const SWEEP_RETRY_S = [2, 5, 15, 30, 60];

type Capture = Extract<ToRadio, { type: "capture" }>;
type Listen = { freqHz: number; settings: ListenSettings; deemphasisUs: number };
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

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** A transfer Chrome reports as failed (NetworkError, a bad status), not a programming error. */
const usbFailed = (err: unknown) =>
  (err instanceof Error && err.name === "NetworkError") || /transfer error|USB read failed|returned (stall|babble)/i.test(String(err));

/** u8 centred on 127.5 (the tuners' format) to int8 (HackRF's, which the decoders take), in place. */
function toCs8(b: Uint8Array) {
  const words = b.byteOffset % 4 === 0 ? b.length >> 2 : 0;
  if (words) {
    const w = new Uint32Array(b.buffer, b.byteOffset, words);
    for (let i = 0; i < words; i++) w[i] ^= 0x80808080;
  }
  for (let i = words * 4; i < b.length; i++) b[i] ^= 0x80;
}

/** Makes this worker the owner of one `radio`. */
export function serve(radio: SoftwareRadio) {
  const worker = new RadioWorker(radio);
  onmessage = (e: MessageEvent<ToRadio>) => worker.message(e.data);
}

class RadioWorker {
  private readonly radio: SoftwareRadio;
  private readonly ready = init();
  private tuner: Tuner | null = null;
  private usb: USBDevice | null = null;
  private range: Range = { minHz: 0, maxHz: 0 };

  // What is wanted, set by messages; the loop does it.
  private scan: ScanSettings | null = null;
  private hold = false;
  private readonly captures: Capture[] = [];
  private listen: Listen | null = null;
  private session: Session | null = null;

  private readonly gain: TunerGain;
  /** The gain the radio is at while it sweeps; null when something else set it. */
  private sweepAt: number | null = null;
  private sw: Sweep | null = null;
  private gridPosted = false;
  /** What the radio receives outside the sweep, for the map and the waterfall (on the grid last sent). */
  private readonly live = new LiveSpectrum(post);
  /** The sweep state goes once the loop is between two pieces of work (a step may be half way). */
  private discard = false;
  /** The radio is set up for the sweep (sample rate, gain); captures and listening change both. */
  private sweepReady = false;
  private sweepFs = 0;
  private sweepFailures = 0;
  private retryAt = 0;

  private chain: ListenChain | DabChain | null = null;
  private rdsClient: RdsClient | null = null;
  private readonly ism = new Ism(post);

  private wake: (() => void) | null = null;
  private loop: Promise<void> = Promise.resolve();

  constructor(radio: SoftwareRadio) {
    this.radio = radio;
    this.gain = new TunerGain(radio.gain);
  }

  // ---------- messages ----------

  async message(m: ToRadio) {
    try {
      if (m.type === "open") await this.open(m.vendorId, m.productId, m.serial, m.nth);
      else if (m.type === "scan") {
        this.scan = m.settings;
        this.sweepFailures = 0;
        this.retryAt = 0;
        this.gain.setting = m.settings.rtlGain;
        this.sweepReady = false;
        this.poke();
      } else if (m.type === "gains") {
        this.gain.setting = m.rtlGain;
        this.sweepReady = false; // taken at the next step of the sweep
      } else if (m.type === "hold") {
        this.hold = m.on;
        this.poke();
      } else if (m.type === "capture") {
        this.captures.push(m);
        this.poke();
      } else if (m.type === "listen") {
        // within the band already streaming: only the demodulator changes
        if (this.listen && this.chain?.retune(m.freqHz, m.settings)) {
          this.listen.freqHz = m.freqHz;
          this.listen.settings = m.settings;
          post({ type: "listening", freqHz: m.freqHz });
        } else {
          // one session at a time, as on HackRF: a new one ends the others
          this.session = null;
          this.listen = { freqHz: m.freqHz, settings: m.settings, deemphasisUs: m.deemphasisUs };
          this.poke();
        }
      } else if (m.type === "stopListen") {
        this.listen = null;
        this.poke();
      } else if (STOPS[m.type]) {
        // only the kind it names: a stop that crossed a newer session of another kind leaves that one on
        if (this.session?.kind === STOPS[m.type]) {
          this.session = null;
          this.poke();
        }
      } else if (m.type === "stop") {
        this.scan = null;
        this.hold = false;
        this.listen = null;
        this.session = null;
        // an IQ recording among them would wait for ever
        for (const c of this.captures) post({ type: "captureFailed", id: c.id, message: `${this.radio.label}: stopped before it began` });
        this.captures.length = 0;
        this.discard = true;
        this.poke();
        post({ type: "stopped" });
      } else if (m.type === "close") await this.close();
      else {
        const s = sessionFor(m, this.radio.rates, (hz, b) => this.place(hz, b), post, this.ism);
        if (!s) return;
        this.listen = null;
        this.session = s;
        this.poke();
      }
    } catch (err) {
      post({ type: "error", message: err instanceof Error ? err.message : String(err) });
    }
  }

  private poke() {
    const w = this.wake;
    this.wake = null;
    w?.();
  }

  // ---------- the radio ----------

  private async open(vendorId: number, productId: number, serial: string, nth?: number) {
    await this.ready;
    const u = await findDevice(vendorId, productId, serial, nth);
    this.usb = u;
    const t = await openRetrying(u, async () => {
      await deadline(u.open());
      return deadline(this.radio.open(u), OPEN_TIMEOUT_MS);
    });
    this.tuner = t;
    this.range = t.range;
    post({ type: "opened", name: t.name, detail: t.detail, ...t.range });
    this.loop = this.work();
  }

  /** Closes and opens the radio again: closing ends the transfers it hung on. Fails if another program has it. */
  private async reopen(): Promise<Tuner> {
    if (!this.usb) throw new Error(`${this.radio.label} is not open`);
    const d = this.usb;
    this.tuner = null;
    this.sweepReady = false;
    await deadline(d.close()).catch(() => {});
    await deadline(d.open());
    this.tuner = await deadline(this.radio.open(d), OPEN_TIMEOUT_MS);
    return this.tuner;
  }

  private async device(): Promise<Tuner> {
    return this.tuner ?? (await this.reopen());
  }

  private async close() {
    this.scan = null;
    this.listen = null;
    this.session = null;
    this.captures.length = 0;
    const u = this.usb;
    this.usb = null;
    this.poke();
    await Promise.race([this.loop, sleep(2000)]);
    await this.tuner?.close().catch(() => {});
    if (!this.tuner) await u?.close().catch(() => {});
    this.tuner = null;
    post({ type: "closed" });
  }

  /** The rate of `b`, tuned to one side of `hz`. */
  private place(hz: number, b: Band) {
    return { fs: b.fs, centerHz: aside(this.range, hz, b.offsetHz) };
  }

  /** Sets the radio up to stream `fs` around `centerHz`; returns where it really is. */
  private async set(t: Tuner, fs: number, centerHz: number): Promise<number> {
    const { label, rates } = this.radio;
    if (fs > rates.max) throw new Error(`${fs / 1e6} MS/s is more than ${label} delivers`);
    if (inGap(this.range, centerHz)) throw new Error(`${label} does not tune to ${centerHz / 1e6} MHz`);
    await t.setRate(fs);
    return t.tune(centerHz);
  }

  // ---------- the loop ----------

  /** One piece of work a round, captures first. */
  private async work() {
    let stalls = 0;
    while (this.usb) {
      if (this.discard) {
        this.sw?.asm.free();
        this.sw = null;
        this.gridPosted = false;
        this.discard = false;
      }
      const capture = this.captures.shift();
      const listen = this.listen;
      // the session it works on: one that ends with an error ends here, not one that replaced it meanwhile
      const s = this.session;
      const scan = this.scan;
      // a sweep with nothing in reach (another page's bands) waits: the UI tells why, from the radio's range
      const job = capture ? "capture" : listen ? "listen" : s ? "session" : scan && !this.hold && this.sweepSpan(scan) ? "sweep" : null;
      if (!job) {
        await new Promise<void>((r) => (this.wake = r));
        continue;
      }
      // a sweep waiting to be tried again; anything else asked for meanwhile goes first
      if (job === "sweep" && Date.now() < this.retryAt) {
        await Promise.race([sleep(this.retryAt - Date.now()), new Promise<void>((r) => (this.wake = r))]);
        this.wake = null;
        continue;
      }
      try {
        if (capture) await this.runCapture(capture);
        else if (listen) await this.runListen(listen);
        else if (s) await this.runSession(s);
        else if (scan) await this.sweepStep(scan);
        stalls = 0;
        if (job === "sweep") this.sweepFailures = 0;
      } catch (err) {
        // a stall or a failed transfer reopens the radio and tries the same work again; a second one in a row is
        // reported
        if ((err instanceof Stalled || usbFailed(err)) && stalls++ === 0 && this.usb) {
          if (capture) this.captures.unshift(capture);
          await this.reopen().catch(() => {});
          continue;
        }
        stalls = 0;
        const message = err instanceof Error ? err.message : String(err);
        if (capture) post({ type: "captureFailed", id: capture.id, message });
        else {
          if (job === "listen") {
            this.listen = null;
            post({ type: "listening", freqHz: null });
          } else if (job === "session") {
            if (s && this.session === s) {
              this.session = null;
              s.end(true);
            }
          } else if (this.usb && this.sweepFailures < SWEEP_RETRY_S.length) {
            const wait = SWEEP_RETRY_S[this.sweepFailures++];
            this.retryAt = Date.now() + wait * 1000;
            post({ type: "error", message: `${this.radio.label}: ${message}` });
            await this.reopen().catch(() => {});
            continue;
          } else {
            this.scan = null;
            this.discard = true;
          }
          post({ type: "error", message: `${this.radio.label}: ${message}` });
        }
      }
    }
  }

  // ---------- sweep ----------

  /** What of the scan's range the radio reaches, or null for nothing. */
  private sweepSpan(s: ScanSettings): [number, number] | null {
    const { minHz, maxHz, gap } = this.range;
    const lo = Math.max(minHz, Math.floor(s.loMhz) * 1e6);
    const hi = Math.min(maxHz, Math.ceil(s.hiMhz) * 1e6);
    return hi > lo && !(gap && lo >= gap[0] && hi <= gap[1]) ? [lo, hi] : null;
  }

  private async sweepStep(s: ScanSettings) {
    const span = this.sweepSpan(s);
    if (!span) return;
    const [lo, hi] = span;
    const t = await this.device();
    if (!this.sweepReady) {
      this.sweepFs = await t.startSweep();
      this.sweepAt = null;
      this.sweepReady = true;
    }
    const binHz = Math.min(s.binHz, this.radio.maxBinHz);
    const key = `${lo}|${hi}|${binHz}`;
    if (!this.sw || this.sw.key !== key) {
      this.sw?.asm.free();
      const asm = new RtlSweep(lo, hi, binHz, t.fft);
      this.sw = { key, plan: "", asm, centers: [], gaps: false, i: 0, busyMs: 0, bytes: 0, lastPreview: 0, done: 0, lastRow: null };
      this.gridPosted = false;
    }
    const w = this.sw;
    const stepHz = w.asm.usable() * this.sweepFs * 0.95;
    const plan = JSON.stringify([s.focusMhz ?? [], s.skipMhz ?? []]);
    if (w.plan !== plan) {
      // other steps: this sweep starts over
      const steps = stepPlan(lo, hi, stepHz, s.focusMhz ?? [], s.skipMhz ?? [], this.range.gap);
      Object.assign(w, { plan, centers: steps.centers, gaps: steps.gaps, i: 0, busyMs: 0, bytes: 0 });
      w.asm.take_row();
    }
    if (!this.gridPosted) {
      const grid = { startHz: w.asm.start_hz(), binHz: w.asm.bin_hz(), bins: w.asm.bins() };
      post({ type: "grid", grid });
      this.live.setGrid(grid);
      this.gridPosted = true;
    }
    const t0 = performance.now();
    const f = w.centers[w.i];
    const g = this.gain.step(f);
    if (g !== this.sweepAt) {
      await t.setGain(g);
      this.sweepAt = g;
    }
    const tuned = await t.tune(f);
    const step = await t.readStep(this.gain.setting === null);
    if (w !== this.sw || this.discard) return;
    if (!step) return; // a short read: the same step again
    if (this.gain.setting === null && step.level) this.gain.measured(f, g, step.level.rms, step.level.clip);
    // on the reference gain's scale whatever this step ran at; a set gain is shown as it is
    w.asm.set_offset_db(this.gain.setting === null ? this.gain.above(g) : 0);
    if (step.iq instanceof Uint8Array) w.asm.push(step.iq, tuned, this.sweepFs);
    else w.asm.push_f32(step.iq, tuned, this.sweepFs);
    w.bytes += step.bytes;
    w.i++;
    const now = performance.now();
    w.busyMs += now - t0;
    if (w.i >= w.centers.length) {
      const row = w.asm.take_row();
      if (w.gaps) w.lastRow = this.fillGaps(row, w.asm, w.lastRow);
      this.gain.passed(stepHz);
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

  /** Bins of left-out steps keep the last spectrum seen there (or the row's median before any): the detector needs
   *  whole rows. What the radio cannot tune to stays empty. Returns a copy for next time. */
  private fillGaps(row: Float32Array, asm: RtlSweep, last: Float32Array | null): Float32Array {
    const finite = row.filter((v) => !Number.isNaN(v)).sort();
    const median = finite.length ? finite[finite.length >> 1] : 0;
    for (let i = 0; i < row.length; i++) {
      if (!Number.isNaN(row[i]) || inGap(this.range, asm.start_hz() + i * asm.bin_hz())) continue;
      row[i] = last && last.length === row.length && !Number.isNaN(last[i]) ? last[i] : median;
    }
    return row.slice();
  }

  // ---------- live spectrum ----------

  /** The spectrum of `iq` (a stream's u8, tuned to `centerHz` at `fs`, at gain `g`) for the map and the waterfall
   *  while the radio does something other than sweep. Before any sweep it gets a grid over the radio's whole range. */
  private liveSpectrum(t: Tuner, iq: Uint8Array, centerHz: number, fs: number, g: number, now = false) {
    this.live.needGrid(() => {
      const asm = new RtlSweep(this.range.minHz, this.range.maxHz, LIVE_BIN_HZ, t.fft);
      const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
      asm.free();
      return grid;
    });
    this.live.push(iq, centerHz, fs, this.gain.above(g) + t.scaledDb, now);
  }

  // ---------- streaming: captures, listening and decoders ----------

  /** Reads the radio without gaps until `onData` returns false: several transfers are queued, and transfers of one
   *  endpoint finish in the order they were queued, so the samples come in order. */
  private async stream(t: Tuner, onData: (b: Uint8Array) => boolean): Promise<void> {
    const u = this.usb;
    if (!u || !this.tuner) throw new Error(`${this.radio.label} is not open`);
    const { bytes, queued } = this.radio.transfer;
    await t.flush();
    let on = true;
    let last = performance.now();
    const one = async () => {
      while (on) {
        const r = await u.transferIn(1, bytes);
        if (!on) return;
        if (r.status === "stall") {
          await u.clearHalt("in", 1);
          continue;
        }
        if (r.status !== "ok" || !r.data) throw new Error(`USB read failed (${r.status})`);
        last = performance.now();
        const b = t.convert(r.data);
        if (!b.length && r.data.byteLength) continue; // nothing that counts yet
        if (!onData(b)) on = false;
      }
    };
    const loops = Array.from({ length: queued }, one);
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
      // the transfers still queued come back within a few tens of milliseconds: the radio keeps streaming
      await Promise.race([Promise.allSettled(loops), sleep(1000)]);
    }
  }

  /** A stream at `fs` without its first 10 ms, which are unsettled after tuning. */
  private settled(t: Tuner, fs: number, onData: (b: Uint8Array) => boolean): Promise<void> {
    let skip = Math.round(fs * 0.01) * 2;
    return this.stream(t, (b) => {
      if (skip > 0) {
        const k = Math.min(skip, b.length);
        b = b.subarray(k);
        skip -= k;
      }
      return onData(b);
    });
  }

  private async runCapture(c: Capture) {
    const t = await this.device();
    this.sweepReady = false;
    if (c.pulses) return this.pulseCapture(t, c);
    if (c.narrow) return this.narrowCapture(t, c);
    const fs = c.sampleRate;
    const centerHz = await this.set(t, fs, c.centerHz);
    const bytes = Math.round(fs * c.seconds) * 2;
    let g = await this.gain.forStream(t, centerHz);
    for (let tries = 0; ; tries++) {
      const body = new Uint8Array(bytes);
      let filled = 0;
      await this.settled(t, fs, (b) => {
        const n = Math.min(b.length, bytes - filled);
        body.set(b.subarray(0, n), filled);
        filled += n;
        return filled < bytes;
      });
      this.liveSpectrum(t, body, centerHz, fs, g, true);
      const { rms, clip: shown } = level(body);
      const clip = Math.max(shown, t.clipped?.() ?? 0);
      // clipped (bursts the short probes missed): once more with less gain, by how much it clipped
      if (clip > 0.005 && tries < 2 && (g > 0 || t.fit)) {
        g = await this.gain.backOff(t, centerHz, g, clip);
        continue;
      }
      toCs8(body);
      post({ type: "capture", id: c.id, cs8: body.buffer, sampleRate: fs, centerHz, vga: g, rms }, [body.buffer]);
      return;
    }
  }

  /** A long capture of a narrow band, moved to zero and decimated in WASM as it comes. */
  private async narrowCapture(t: Tuner, c: Capture) {
    const { fs, centerHz } = this.place(c.centerHz, this.radio.rates.narrow);
    const tuned = await this.set(t, fs, centerHz);
    const g = await this.gain.forStream(t, tuned);
    const nc = new NarrowCapture(fs, c.centerHz - tuned, Math.round(fs / c.sampleRate));
    try {
      const want = Math.round(c.sampleRate * c.seconds);
      await this.settled(t, fs, (b) => {
        this.liveSpectrum(t, b, tuned, fs, g);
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
  private async pulseCapture(t: Tuner, c: Capture) {
    const fs = c.sampleRate;
    const centerHz = await this.set(t, fs, c.centerHz);
    // low: the noise a few levels up, so that the beam's pulses, 30 dB over the sidelobes, are not cut off
    const g = await this.gain.forStream(t, centerHz, PULSE_RMS, true);
    const pc = new PulseCapture(fs);
    try {
      const want = Math.round(fs * c.seconds);
      await this.settled(t, fs, (b) => {
        this.liveSpectrum(t, b, centerHz, fs, g);
        toCs8(b);
        pc.push(b);
        return pc.samples() < want;
      });
      const bytes = pc.finish();
      const buf = bytes.buffer as ArrayBuffer;
      post({ type: "capture", id: c.id, cs8: buf, sampleRate: fs, centerHz, vga: g, rms: 0 }, [buf]);
    } finally {
      pc.free();
    }
  }

  private readonly rds = () => (this.rdsClient ??= new RdsClient());

  private async runListen(req: Listen) {
    const t = await this.device();
    this.sweepReady = false;
    const { mode } = req.settings;
    const { rates } = this.radio;
    // DAB tuned to the block centre: its middle carrier is empty, so the DC spike costs nothing
    const dab = mode === "dab";
    const { fs, centerHz } = dab ? { fs: DAB_FS, centerHz: req.freqHz } : this.place(req.freqHz, mode === "wfm" ? rates.fm : rates.voice);
    const center = await this.set(t, fs, centerHz);
    // a broadcast is always there, a voice comes and goes
    const g = await this.gain.forStream(t, center, TARGET_RMS, !dab && mode !== "wfm");
    const c = dab ? new DabChain(fs, center, req.freqHz, req.settings, post) : new ListenChain(fs, center, req.freqHz, req.settings, req.deemphasisUs, this.rds, post);
    this.chain = c;
    post({ type: "listening", freqHz: req.freqHz });
    try {
      await this.stream(t, (b) => {
        if (this.listen !== req || !this.usb) return false;
        this.liveSpectrum(t, b, center, fs, g);
        toCs8(b);
        c.push(b);
        return true;
      });
    } finally {
      this.chain = null;
      c.free();
      // stopped, not replaced by another channel
      if (!this.listen) post({ type: "listening", freqHz: null });
    }
  }

  /** The radio tuned for `s`, its samples to the decoder until a stop or another session replaces it. */
  private async runSession(s: Session) {
    try {
      const t = await this.device();
      this.sweepReady = false;
      const centerHz = await this.set(t, s.fs, s.centerHz);
      // VDL2's aircraft arrive a little over the noise and need the full level; the rest are pulses with quiet between
      const g = await this.gain.forStream(t, centerHz, ["vdl2", "acars", "ais"].includes(s.kind) ? TARGET_RMS : PULSE_RMS, true);
      if (this.session !== s) return;
      s.begin(centerHz);
      let last = performance.now();
      await this.stream(t, (b) => {
        if (this.session !== s || !this.usb) return false;
        this.liveSpectrum(t, b, centerHz, s.fs, g);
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
      // stopped or replaced; a stall leaves it on, for the loop to try again after reopening the radio
      if (this.session !== s) s.end(this.session?.kind !== s.kind);
    }
  }
}

/** Step centres over lo..hi, leaving out steps that touch none of the focus bands or lie wholly in a skipped one, and
 *  the stretch the radio cannot tune to: the last step below it moves down rather than reach into it. */
export function stepPlan(lo: number, hi: number, stepHz: number, focus: [number, number][], skip: [number, number][], gap?: [number, number]) {
  const parts = gap ? [[lo, Math.min(hi, gap[0])], [Math.max(lo, gap[1]), hi]] : [[lo, hi]];
  const all: number[] = [];
  for (const [a, b] of parts) {
    if (b <= a) continue;
    for (let f = a + stepHz / 2; f - stepHz / 2 < b; f += stepHz) all.push(gap && b <= gap[0] ? Math.min(f, gap[0] - stepHz / 2) : f);
  }
  const touches = (f: number, [a, b]: [number, number]) => f - stepHz / 2 < b * 1e6 && f + stepHz / 2 > a * 1e6;
  const inside = (f: number, [a, b]: [number, number]) => f - stepHz / 2 >= a * 1e6 && f + stepHz / 2 <= b * 1e6;
  const kept = all.filter((f) => (!focus.length || focus.some((r) => touches(f, r))) && !skip.some((r) => inside(f, r)));
  return kept.length ? { centers: kept, gaps: kept.length < all.length } : { centers: all, gaps: false };
}
