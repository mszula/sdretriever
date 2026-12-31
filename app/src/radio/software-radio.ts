// Runs one radio that has no hardware sweep, whichever it is (tuner.ts is what it needs of it): the sweep retunes step
// by step and builds rows in Rust/WASM. The radio does one thing at a time: a loop takes the next piece of work each
// round (a capture for recognition, a session, or one step of the sweep), so the sweep stops where it is for the others
// and carries on from the same step afterwards.
import { radioHz, trueHz } from "../clock.ts";
import { RtlSweep } from "../dsp/pkg/sdretriever_dsp.js";
import { openRetrying, type ScanSettings, type ToRadio } from "./protocol.ts";
import { post, RadioWorker, SWEEP_RETRY_S, textOf, type Capture, type NewGains, type Open, type Tuned } from "./radio-worker.ts";
import { filling, PULSE_RMS, settled, type Band, type OnData, type Tuning } from "./reception.ts";
import { STATE, type Kind, type Session } from "./sessions.ts";
import { aside, CONVERTED, inGap, SOFTWARE_FROM_HZ, type Range, type ShortWaves } from "./spec.ts";
import { deadline, level, STEP_TIMEOUT_MS, Stalled, type DvbtReceiver, type DvbtSignal, type SoftwareRadio, type Tuner } from "./tuner.ts";
import { TunerGain } from "./tuner-gain.ts";

const PREVIEW_MS = 500;
/** How often the radio's own demodulator is asked how well it receives. */
const SIGNAL_MS = 1000;
const OPEN_TIMEOUT_MS = 6000; // init and tuner calibration, a few hundred transfers
/** Bins of the grid that spectra land on before any sweep. */
const LIVE_BIN_HZ = 25_000;

/** A tuned radio, and by which tuner: a radio opened again gets a new one. */
type At = Tuned & { tuner: Tuner };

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

/** Tunes for `hz` a radio whose clock is `ppm` off (clock.ts), behind a converter that adds `up`; where the middle of its
 *  samples really is. */
async function tuneFor(t: Tuner, hz: number, ppm: number, up: number): Promise<number> {
  return trueHz(await t.tune(radioHz(hz + up, ppm)), ppm) - up;
}

/** Makes this worker the owner of one `radio`. */
export function serve(radio: SoftwareRadio) {
  const worker = new SoftwareWorker(radio);
  onmessage = (e: MessageEvent<ToRadio>) => worker.message(e.data);
}

class SoftwareWorker extends RadioWorker<At> {
  private readonly radio: SoftwareRadio;
  private tuner: Tuner | null = null;
  private usb: USBDevice | null = null;
  /** DC on the antenna socket as last asked for: off when the radio opens, the same again when it is reopened. */
  private antenna = false;
  private range: Range = { minHz: 0, maxHz: 0 };
  private shortWaves: ShortWaves | undefined;
  /** What a converter before the radio adds, Hz. */
  private up = 0;

  // What is wanted, set by messages (and `session`); the loop does it.
  private scan: ScanSettings | null = null;
  private hold = false;
  private readonly captures: Capture[] = [];

  private readonly gain: TunerGain;
  protected readonly radarRms = PULSE_RMS;
  /** The gain the radio is at while it sweeps; null when something else set it. */
  private sweepAt: number | null = null;
  private sw: Sweep | null = null;
  private gridPosted = false;
  /** The sweep state goes once the loop is between two pieces of work (a step may be half way). */
  private discard = false;
  /** The radio is set up for the sweep (sample rate, gain); captures and sessions change both. */
  private sweepReady = false;
  private sweepFs = 0;
  private sweepFailures = 0;
  private retryAt = 0;

  private wake: (() => void) | null = null;
  private loop: Promise<void> = Promise.resolve();

  constructor(radio: SoftwareRadio) {
    super(radio.rates);
    this.radio = radio;
    this.gain = new TunerGain(radio.gain);
  }

  // ---------- messages ----------

  async message(m: ToRadio) {
    try {
      await this.handle(m);
    } catch (err) {
      post({ type: "error", message: textOf(err) });
    }
  }

  protected sweepOver(s: ScanSettings) {
    this.scan = s;
    this.sweepFailures = 0;
    this.retryAt = 0;
    this.gain.setting = s.rtlGain;
    this.sweepReady = false;
    this.poke();
  }

  protected changeGains(g: NewGains) {
    this.gain.setting = g.rtlGain;
    this.sweepReady = false; // taken at the next step of the sweep
  }

  protected holdSweep(on: boolean) {
    this.hold = on;
    this.poke();
  }

  protected take(c: Capture) {
    this.captures.push(c);
    this.poke();
  }

  protected run(s: Session) {
    if (this.session?.retune?.(s)) return;
    this.session = s;
    this.poke();
  }

  protected end(kind: Kind) {
    if (this.session?.kind !== kind) return;
    this.session.stopped = true;
    this.session = null;
    this.poke();
  }

  protected stop() {
    this.scan = null;
    this.hold = false;
    this.session = null;
    // an IQ recording among them would wait for ever
    for (const c of this.captures) post({ type: "captureFailed", id: c.id, message: `${this.radio.label}: stopped before it began` });
    this.captures.length = 0;
    this.discard = true;
    this.poke();
    post({ type: "stopped" });
  }

  private poke() {
    const w = this.wake;
    this.wake = null;
    w?.();
  }

  // ---------- the radio ----------

  protected async open(m: Open) {
    const u = await this.find(m);
    this.usb = u;
    const t = await openRetrying(u, async () => {
      await deadline(u.open());
      return deadline(this.radio.open(u), OPEN_TIMEOUT_MS);
    });
    // whatever the program before left
    this.antenna = false;
    await t.setAntennaPower?.(false);
    this.tuner = t;
    this.shortWaves = m.shortWaves;
    if (m.shortWaves === "direct") t.sampleDirectly?.();
    this.up = typeof m.shortWaves === "number" ? m.shortWaves : 0;
    this.range = this.up ? CONVERTED : t.range;
    post({ type: "opened", name: t.name, detail: t.detail, ...this.range });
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
    const t = await deadline(this.radio.open(d), OPEN_TIMEOUT_MS);
    // the same radio: off is still off
    if (this.antenna) await t.setAntennaPower?.(true);
    if (this.shortWaves === "direct") t.sampleDirectly?.();
    this.tuner = t;
    return t;
  }

  /** At once, also while the radio works: the tuner keeps it apart from its own requests. */
  protected async antennaPower(on: boolean) {
    try {
      const t = this.tuner;
      if (!t) throw new Error(`${this.radio.label} is not open`);
      if (!t.setAntennaPower) throw new Error(`${this.radio.label} can't power an antenna`);
      await t.setAntennaPower(on);
      this.antenna = on;
    } finally {
      post({ type: "antennaPower", on: this.antenna });
    }
  }

  private async device(): Promise<Tuner> {
    return this.tuner ?? (await this.reopen());
  }

  protected async close() {
    this.scan = null;
    this.session = null;
    this.captures.length = 0;
    const u = this.usb;
    this.usb = null;
    this.poke();
    await Promise.race([this.loop, sleep(2000)]);
    if (this.antenna) await this.tuner?.setAntennaPower?.(false).catch(() => {});
    this.antenna = false;
    await this.tuner?.close().catch(() => {});
    if (!this.tuner) await u?.close().catch(() => {});
    this.tuner = null;
    post({ type: "closed" });
  }

  protected place(hz: number, b: Band) {
    return { fs: b.fs, centerHz: aside(this.range, hz, b.offsetHz) };
  }

  /** Sets the radio up to stream `fs` around `centerHz`, on a clock `ppm` off; returns where it really is. */
  private async set(t: Tuner, fs: number, centerHz: number, ppm: number): Promise<number> {
    const { label, rates } = this.radio;
    if (fs > rates.max) throw new Error(`${fs / 1e6} MS/s is more than ${label} delivers`);
    if (inGap(this.range, centerHz)) throw new Error(`${label} does not tune to ${centerHz / 1e6} MHz`);
    await t.setRate(fs);
    return tuneFor(t, centerHz, ppm, this.up);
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
      // the session it works on: one that ends with an error ends here, not one that replaced it meanwhile
      const s = this.session;
      const scan = this.scan;
      // a sweep with nothing in reach (another page's bands) waits: the UI tells why, from the radio's range
      const job = capture ? "capture" : s ? "session" : scan && !this.hold && this.sweepSpan(scan) ? "sweep" : null;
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
        if (capture) await this.capture(capture);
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
        const message = textOf(err);
        if (capture) post({ type: "captureFailed", id: capture.id, message });
        else {
          if (job === "session") {
            if (s && this.session === s) {
              this.session = null;
              this.ended(s);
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
    const lo = Math.max(minHz, SOFTWARE_FROM_HZ, Math.floor(s.loMhz) * 1e6);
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
      this.useGrid({ startHz: w.asm.start_hz(), binHz: w.asm.bin_hz(), bins: w.asm.bins() });
      this.gridPosted = true;
    }
    const t0 = performance.now();
    const f = w.centers[w.i];
    const gainless = t.gainless?.(f) ?? false;
    const auto = () => this.gain.setting === null && !gainless; // it may be set meanwhile
    const g = this.gain.step(f);
    if (!gainless && g !== this.sweepAt) {
      await t.setGain(g);
      this.sweepAt = g;
    }
    const tuned = await tuneFor(t, f, this.clock, this.up);
    const step = await t.readStep(auto());
    if (w !== this.sw || this.discard) return;
    if (!step) return; // a short read: the same step again
    if (auto() && step.level) this.gain.measured(f, g, step.level.rms, step.level.clip);
    // on the reference gain's scale whatever this step ran at; a set gain is shown as it is
    w.asm.set_offset_db(auto() ? this.gain.above(g) : 0);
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

  /** The spectrum of `iq` (a stream's u8) for the map and the waterfall while the radio does something other than
   *  sweep. Before any sweep it gets a grid over the radio's whole range. */
  private liveSpectrum({ tuner, centerHz, fs, gainDb }: At, iq: Uint8Array, now = false) {
    this.live.needGrid(() => {
      const asm = new RtlSweep(this.range.minHz, this.range.maxHz, LIVE_BIN_HZ, tuner.fft);
      const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
      asm.free();
      return grid;
    });
    this.live.push(iq, centerHz, fs, this.gain.above(gainDb) + tuner.scaledDb, now);
  }

  // ---------- streaming: captures and sessions ----------

  protected async tune({ fs, centerHz, rms, bursts }: Tuning): Promise<At> {
    const tuner = await this.device();
    this.sweepReady = false;
    const ppm = this.clock;
    const tuned = await this.set(tuner, fs, centerHz, ppm);
    return { tuner, fs, centerHz: tuned, gainDb: await this.gain.forStream(tuner, tuned, rms, bursts), ppm };
  }

  /** Reads the radio without gaps until `onData` returns false: several transfers are queued, and transfers of one
   *  endpoint finish in the order they were queued, so the samples come in order. */
  private async read(t: Tuner, onData: OnData): Promise<void> {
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

  /** What a stream gives as the decoders take it; the map sees it too. */
  private heard(at: At, b: Uint8Array): Uint8Array {
    this.liveSpectrum(at, b);
    toCs8(b);
    return b;
  }

  protected stream(at: At, onData: OnData): Promise<void> {
    return this.read(at.tuner, settled(at.fs, (b) => onData(this.heard(at, b))));
  }

  protected async record(at: At, bytes: number) {
    const cs8 = new Uint8Array(bytes);
    await this.read(at.tuner, settled(at.fs, filling(cs8)));
    this.liveSpectrum(at, cs8, true);
    const { rms, clip } = level(cs8);
    toCs8(cs8);
    return { cs8, rms, clip: Math.max(clip, at.tuner.clipped?.() ?? 0) };
  }

  protected async quieter(at: At, clip: number, tries: number): Promise<boolean> {
    if (tries === 2 || (at.gainDb <= 0 && !at.tuner.fit) || at.tuner.gainless?.(at.centerHz)) return false;
    at.gainDb = await this.gain.backOff(at.tuner, at.centerHz, at.gainDb, clip);
    return true;
  }

  // ---------- DVB-T by the radio's own demodulator ----------

  protected override async capture(c: Capture) {
    if (c.dvbtHz === undefined) return super.capture(c);
    const rx = (await this.device()).dvbt;
    if (!rx) throw new Error(`${this.radio.label} has no DVB-T receiver`);
    const parts: Uint8Array[] = [];
    let tps: DvbtSignal["tps"] | null = null;
    let seconds = 0;
    await this.demodulating(async (t) => {
      if (!(await rx.tune(radioHz(c.centerHz, this.clock), c.dvbtHz!))) return;
      let from = 0;
      await this.read(t, (b) => {
        if (!this.usb) return false;
        const now = performance.now();
        from ||= now;
        seconds = (now - from) / 1000;
        parts.push(b);
        return seconds < c.seconds;
      });
      // asked at the end: by now it has read them many times over
      tps = (await rx.signal())?.tps ?? null;
    });
    const cs8 = joined(parts);
    post({ type: "capture", id: c.id, cs8, sampleRate: 0, centerHz: c.centerHz, vga: 0, rms: 0, dvbt: { widthHz: c.dvbtHz, seconds, tps } }, [cs8]);
  }

  /** Watching: the transport stream to `s` until a stop or another session replaces it. */
  private async receive(s: Session, { widthHz, begin, push }: NonNullable<Session["packets"]>, rx: DvbtReceiver) {
    await this.demodulating(async (t) => {
      const hz = s.tv!.freqHz;
      if (!(await rx.tune(radioHz(hz, this.clock), widthHz))) throw new Error(`no DVB-T signal on ${hz / 1e6} MHz`);
      if (this.session !== s) return;
      begin();
      let merDb: number | null = null;
      let asked = 0;
      await this.read(t, (b) => {
        if (this.session !== s || !this.usb) return false;
        const now = performance.now();
        if (now - asked > SIGNAL_MS) {
          asked = now;
          // beside the stream: the next piece goes with what it says; if it fails, so does the stream
          rx.signal().then((v) => (merDb = v?.cnrDb ?? null), () => {});
        }
        push(b, merDb);
        return true;
      });
    });
  }

  /** `f` with the radio's own demodulator at work; the radio is opened again after it, as that is the only way back to
   *  samples. */
  private async demodulating(f: (t: Tuner) => Promise<void>) {
    const t = await this.device();
    this.sweepReady = false;
    try {
      await f(t);
    } finally {
      if (this.usb) await this.reopen();
    }
  }

  /** The radio tuned for `s`, its samples to the decoder until a stop or another session replaces it. */
  private async runSession(s: Session) {
    try {
      const { dvbt } = await this.device();
      if (s.packets && dvbt) return await this.receive(s, s.packets, dvbt);
      if (s.stretch) return await this.receiveStretch(s, s.stretch);
      const at = await this.tune(s.tuning());
      if (this.session !== s) return;
      s.begin(at);
      const feed = this.feed(s, at);
      await this.read(at.tuner, (b) => {
        if (this.session !== s || !this.usb) return false;
        feed(this.heard(at, b));
        return true;
      });
    } finally {
      // stopped or replaced; a stall leaves it on, for the loop to try again after reopening the radio
      if (this.session === s) s.brokeOff?.();
      else this.ended(s);
    }
  }

  /** A stretch and its search, a round of the loop: the next round makes the next one. */
  private async receiveStretch(s: Session, { seconds, search }: NonNullable<Session["stretch"]>) {
    const at = await this.tune(s.tuning());
    if (this.session !== s) return;
    s.begin(at);
    const cs8 = new Uint8Array(Math.round(at.fs * seconds) * 2);
    const fill = filling(cs8);
    await this.stream(at, (b) => this.session === s && !!this.usb && fill(b));
    if (this.session !== s) return;
    const found = await search(cs8, at);
    if (this.session === s) post(found);
  }

  /** Frees a session that is over, and tells the app (not when the app stopped it, or when one of the same kind replaced
   *  it, which the app already shows). */
  private ended(s: Session) {
    const replaced = this.session?.kind === s.kind;
    this.recent = null;
    s.free(replaced);
    if (!replaced && !s.stopped) post(STATE[s.kind](null));
  }
}

function joined(parts: Uint8Array[]): ArrayBuffer {
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    all.set(p, at);
    at += p.length;
  }
  return all.buffer;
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
