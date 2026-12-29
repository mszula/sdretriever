// Plays a recording (recordings.ts) as if it were a radio: over and over, as fast as it was recorded. Every row of its
// sweep is the spectrum of the whole band at the moment being played. A session gets the band it asks for at the rate it
// asks for (Retuner), in real time, and a capture for recognition gets it at once.
import { trueHz } from "../clock.ts";
import { Retuner, RtlSweep } from "../dsp/pkg/sdretriever_dsp.js";
import { floats, SAMPLE_BYTES, type Recording } from "../recordings.ts";
import type { ToRadio } from "./protocol.ts";
import { post, RadioWorker, textOf, type Capture, type Open, type Tuned } from "./radio-worker.ts";
import { PULSE_RMS, TARGET_RMS, WIDE_RATES, type Band, type OnData, type Rates, type Tuning } from "./reception.ts";
import { ROW_MS } from "./recording.ts";
import { STATE, type Kind, type Session } from "./sessions.ts";
import { NARROW } from "./spec.ts";
import { level } from "./tuner.ts";

/** FFTs in a row of the spectrum. */
const ROW_FFTS = 64;
/** Empty bins on both sides of the band: the detector takes what lies past the ends of its grid for more of the same. */
const EMPTY_BINS = 2;
/** The rates that recognition asks for to get as much as there is. Of a slower recording it gets all, as it is; every other
 *  rate is that of some standard, and the decoder insists on it. */
const AS_MUCH_AS_THERE_IS = [NARROW.sampleRate, 20_000_000];
/** Samples read from the file at once, for a capture. */
const PIECE = 1 << 20;
/** A piece of a session's stream, seconds. */
const PLAYED_S = 0.05;
/** The longest capture that is made smaller as it comes (of the distress beacons' band), seconds. */
const LONGEST_S = 54;
/** Rates this close are the same (a file's name rounds DVB-T's 64/7 MS/s to a whole number): far less than any clock is
 *  off, and changing one takes longer than a wide recording plays. */
const SAME_RATE = 1e-6;

/** Of a faster recording analogue video gets only its own part. */
const MOST_PICTURE_FS = 20_500_000;

/** `retuner`: makes what cuts the band out, null where it is the recording's own. `scale`: what brings its samples to the
 *  level asked for. `from`: the sample that was being played. */
type At = Tuned & { retuner: (() => Retuner) | null; scale: number; from: number };

const db = (ratio: number) => 20 * Math.log10(ratio);

/** Makes this worker play the recording it is sent. */
export function serve() {
  const worker = new RecordingWorker();
  onmessage = (e: MessageEvent<ToRadio>) => void worker.message(e.data);
}

class RecordingWorker extends RadioWorker<At> {
  private file: Recording | null = null;
  /** Its samples, and how many in a second. */
  private total = 0;
  private fs = 0;
  /** Brings a recording of finer samples than 8 bits, which may be very quiet, to a radio's level. */
  private scale = 1;
  /** When the recording would have been at its beginning, on the clock of `performance`. */
  private began = 0;

  private scanning = false;
  private readonly captures: Capture[] = [];
  private asm: RtlSweep | null = null;
  private fft = 0;
  private rows = 0;

  private wake: (() => void) | null = null;
  private loop: Promise<void> = Promise.resolve();

  protected readonly radarRms = PULSE_RMS;
  protected readonly offAir = false;

  constructor() {
    const rates: Rates = { max: Infinity, ...WIDE_RATES };
    super(rates);
    // as recorded: making it over would cost more than the picture does
    rates.picture = (p) => (this.fs > MOST_PICTURE_FS ? p : { fs: this.fs, centerHz: this.centerHz });
  }

  // ---------- messages ----------

  async message(m: ToRadio) {
    try {
      await this.handle(m);
    } catch (err) {
      post({ type: "error", message: textOf(err) });
    }
  }

  protected async open({ recording }: Open) {
    await this.ready;
    if (!recording) throw new Error("no recording to play");
    this.file = recording;
    this.fs = recording.sampleRate;
    this.total = recording.samples.size / SAMPLE_BYTES[recording.format];
    this.scale = this.eightBit ? 1 : await this.scaleFor(null, TARGET_RMS, false);
    this.began = performance.now();
    const { name, centerHz } = recording;
    post({ type: "opened", name, detail: "", minHz: Math.max(0, centerHz - this.fs / 2), maxHz: centerHz + this.fs / 2 });
    this.loop = this.work();
  }

  protected sweepOver() {
    this.scanning = true;
    this.poke();
  }

  protected changeGains() {}

  /** It goes on through a round of recognition: what a capture takes from the file is not taken from the sweep. */
  protected holdSweep() {}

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
    this.scanning = false;
    this.session = null;
    for (const c of this.captures) post({ type: "captureFailed", id: c.id, message: "stopped before it began" });
    this.captures.length = 0;
    this.poke();
    post({ type: "stopped" });
  }

  protected async close() {
    this.file = null;
    this.scanning = false;
    this.session = null;
    this.captures.length = 0;
    this.poke();
    await this.loop;
    this.asm?.free();
    this.asm = null;
    post({ type: "closed" });
  }

  protected async antennaPower() {
    post({ type: "antennaPower", on: false });
  }

  private poke() {
    const w = this.wake;
    this.wake = null;
    w?.();
  }

  /** Waits so long, or until there is something else to do. */
  private async pause(ms = Infinity) {
    let timer: ReturnType<typeof setTimeout> | undefined;
    await new Promise<void>((r) => {
      this.wake = r;
      if (ms < Infinity) timer = setTimeout(r, Math.max(0, ms));
    });
    clearTimeout(timer);
    this.wake = null;
  }

  // ---------- the loop ----------

  /** One piece of work a round, captures first. */
  private async work() {
    while (this.file) {
      const capture = this.captures.shift();
      const s = this.session;
      try {
        if (capture) await this.capture(capture);
        else if (s) await this.runSession(s);
        else if (this.scanning) await this.row();
        else await this.pause();
      } catch (err) {
        const message = textOf(err);
        if (capture) post({ type: "captureFailed", id: capture.id, message });
        else {
          if (s && this.session === s) {
            this.session = null;
            this.ended(s);
          } else if (!s) this.scanning = false;
          post({ type: "error", message });
        }
      }
    }
  }

  // ---------- the file ----------

  private get eightBit(): boolean {
    return this.file?.format === "ci8" || this.file?.format === "cu8";
  }

  /** The middle of its band, on the true scale. */
  private get centerHz(): number {
    return trueHz(this.file?.centerHz ?? 0, this.clock);
  }

  /** The sample being played now. */
  private position(): number {
    return Math.floor((((performance.now() - this.began) / 1000) * this.fs) % this.total);
  }

  /** The bytes of `count` samples from `from` on, fewer at the end of the file. */
  private bytes(from: number, count: number): Promise<ArrayBuffer> {
    if (!this.file) throw new Error("the recording is not open");
    const size = SAMPLE_BYTES[this.file.format];
    return this.file.samples.slice(from * size, Math.min(this.total, from + count) * size).arrayBuffer();
  }

  private async samples(from: number, count: number): Promise<Float32Array<ArrayBuffer>> {
    return floats(await this.bytes(from, count), this.file?.format ?? "ci8");
  }

  /** The same as int8, at the level and through the retuner given. */
  private async heard({ scale }: At, r: Retuner | null, from: number, count: number): Promise<Uint8Array> {
    if (r) return r.push_cs8(await this.samples(from, count), scale);
    if (!this.eightBit) return new Uint8Array(Int8Array.from(await this.samples(from, count), (v) => Math.max(-128, Math.min(127, Math.round(v * scale * 128)))).buffer);
    // what was recorded, to the bit
    const cs8 = new Uint8Array(await this.bytes(from, count));
    if (this.file?.format === "cu8") for (let i = 0; i < cs8.length; i++) cs8[i] ^= 0x80;
    return cs8;
  }

  // ---------- sweep ----------

  private async row() {
    const start = performance.now();
    const asm = (this.asm ??= this.grid());
    const count = Math.min(this.total, ROW_FFTS * this.fft);
    const iq = await this.samples(Math.min(this.position(), this.total - count), count);
    withoutDc(iq, this.fft);
    asm.push_f32(iq, this.centerHz, this.fs);
    const row = asm.take_row();
    post({ type: "row", row, partial: false, sweep: ++this.rows, sweepMs: ROW_MS, mbps: (this.fs * (iq.BYTES_PER_ELEMENT * 2)) / 1e6 }, [row.buffer]);
    await this.pause(ROW_MS - (performance.now() - start));
  }

  /** The grid of its rows: bins as fine as its band is narrow. */
  private grid(): RtlSweep {
    const { fs } = this;
    const bin = fs > 6e6 ? 50e3 : fs >= 1e6 ? 20e3 : fs / 50;
    this.fft = 2 ** Math.ceil(Math.log2((4 * fs) / bin));
    const half = 0.4 * fs + EMPTY_BINS * bin; // the sweep keeps the middle 80% of a step
    const asm = new RtlSweep(Math.max(0, this.centerHz - half), this.centerHz + half, bin, this.fft);
    asm.set_dc_notch_hz(0); // it is taken out of the samples: a signal in the middle of a recording is what it was made for
    asm.set_offset_db(-db(this.scale));
    this.useGrid({ startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() });
    return asm;
  }

  // ---------- captures and sessions ----------

  /** On the target itself: the recording's own DC spike stays where it is. */
  protected place(hz: number, b: Band) {
    return { fs: b.fs, centerHz: hz };
  }

  /** For a capture. */
  protected tune(t: Tuning): Promise<At> {
    const all = t.fs > this.fs && AS_MUCH_AS_THERE_IS.includes(t.fs);
    return this.tuned(all ? { ...t, fs: this.fs, centerHz: this.centerHz } : t);
  }

  private async tuned({ fs, centerHz, rms, bursts }: Tuning): Promise<At> {
    const offset = centerHz - this.centerHz;
    const retuner = Math.abs(fs / this.fs - 1) < SAME_RATE && Math.abs(offset) < 1 ? null : () => new Retuner(this.fs, fs, offset);
    const scale = !retuner && this.eightBit ? 1 : await this.scaleFor(retuner, rms, bursts);
    return { fs, centerHz, ppm: this.clock, gainDb: db(scale), retuner, scale, from: this.position() };
  }

  /** What brings a band of the recording to the RMS asked for (of 8-bit samples) without clipping, going by a dozen
   *  looks at it. `bursts`: the quiet between them is what counts. */
  private async scaleFor(retuner: (() => Retuner) | null, rms: number, bursts: boolean): Promise<number> {
    const looks = 12;
    const count = Math.min(Math.floor(this.total / looks), Math.max(8192, Math.round(this.fs * 0.005)));
    const r = retuner?.();
    const powers: number[] = [];
    let peak = 0;
    try {
      for (let k = 0; k < looks; k++) {
        const x = await this.samples(Math.floor((k * (this.total - count)) / (looks - 1)), count);
        const y = r ? r.push(x) : x;
        let sum = 0;
        for (const v of y) {
          sum += v * v;
          peak = Math.max(peak, Math.abs(v));
        }
        if (y.length) powers.push(sum / y.length);
      }
    } finally {
      r?.free();
    }
    powers.sort((a, b) => a - b);
    const power = bursts ? powers[powers.length >> 1] : powers.reduce((a, b) => a + b, 0) / powers.length;
    if (!(power > 0) || !Number.isFinite(power)) return 1; // silence
    return Math.min(rms / 128 / Math.sqrt(power), 0.9 / peak);
  }

  /** Its spectrum, on the scale of the rows. */
  private show(at: At, cs8: Uint8Array, now = false) {
    this.live.needGrid(() => {
      const asm = (this.asm ??= this.grid());
      return { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
    });
    this.live.pushCs8(cs8, at.centerHz, at.fs, at.gainDb - db(this.scale), now);
  }

  /** The last so many samples before the moment being played, or the whole recording if it is shorter. */
  protected async record(at: At, bytes: number) {
    const cs8 = new Uint8Array(bytes);
    const count = Math.min(this.total, Math.ceil((bytes / 2) * (this.fs / at.fs)));
    const from = Math.max(0, Math.min(this.total, at.from) - count);
    let filled = 0;
    const r = at.retuner?.() ?? null;
    try {
      for (let k = 0; k < count && filled < bytes; k += PIECE) {
        const b = await this.heard(at, r, from + k, Math.min(PIECE, count - k));
        cs8.set(b.subarray(0, bytes - filled), filled);
        filled += Math.min(b.length, bytes - filled);
      }
    } finally {
      r?.free();
    }
    const got = filled < bytes ? cs8.slice(0, filled) : cs8;
    this.show(at, got, true);
    // as a radio's own bytes, which `level` measures
    return { cs8: got, ...level(got.map((b) => b ^ 0x80)) };
  }

  protected async stream(at: At, onData: OnData) {
    const r = at.retuner?.() ?? null;
    try {
      // a stretch that is long enough, if the recording has one
      let from = Math.max(0, Math.min(at.from, this.total - LONGEST_S * this.fs));
      while (from < this.total) {
        const b = await this.heard(at, r, from, PIECE);
        this.show(at, b);
        if (!onData(b)) return;
        from += PIECE;
      }
    } finally {
      r?.free();
    }
  }

  /** What clipped when it was recorded stays so. */
  protected async quieter(at: At, _clip: number, tries: number): Promise<boolean> {
    if (tries === 2 || (!at.retuner && this.eightBit)) return false;
    at.scale /= 2;
    at.gainDb = db(at.scale);
    return true;
  }

  /** The recording from the moment being played on, over and over, to the session's decoder until a stop or another
   *  session replaces it. A decoder that can't keep up makes it play slower. */
  private async runSession(s: Session) {
    let r: Retuner | null = null;
    try {
      const at = await this.tuned(s.tuning());
      if (this.session !== s) return;
      r = at.retuner?.() ?? null;
      s.begin(at);
      const feed = this.feed(s, at);
      const count = Math.ceil(this.fs * PLAYED_S);
      let from = at.from;
      let due = performance.now();
      while (this.session === s && this.file) {
        const b = await this.heard(at, r, from, count);
        const played = Math.min(count, this.total - from);
        from = (from + played) % this.total;
        due = Math.max(due + (played / this.fs) * 1000, performance.now() - 1000);
        while (this.session === s && performance.now() < due) await this.pause(due - performance.now());
        if (this.session !== s) return;
        this.show(at, b);
        feed(b);
      }
    } finally {
      r?.free();
      if (this.session !== s) this.ended(s);
    }
  }

  /** Frees a session that is over, and tells the app (not when the app stopped it, or when one of the same kind replaced
   *  it, which the app already shows). */
  private ended(s: Session) {
    const replaced = this.session?.kind === s.kind;
    s.free(replaced);
    if (!replaced && !s.stopped) post(STATE[s.kind](null));
  }
}

/** Takes out what stands still in every `n` samples: a receiver's DC spike in the middle of its band. */
function withoutDc(iq: Float32Array, n: number) {
  for (let at = 0; at + 2 * n <= iq.length; at += 2 * n) {
    let [i, q] = [0, 0];
    for (let k = at; k < at + 2 * n; k += 2) {
      i += iq[k];
      q += iq[k + 1];
    }
    for (let k = at; k < at + 2 * n; k += 2) {
      iq[k] -= i / n;
      iq[k + 1] -= q / n;
    }
  }
}
