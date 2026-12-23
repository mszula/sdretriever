// What the radios with samples finer than 8 bits, at the few rates their firmware lists, have in common for
// software-radio.ts (Airspy R2 and Mini, Airspy HF+): a stream at any rate up to theirs and brought to a good level in
// 8 bits, and what they still hold from before a pause or a retune left out.
import { Resampler, RtlSweep } from "../dsp/pkg/sdretriever_dsp.js";
import type { Level } from "./reception.ts";
import type { Range } from "./spec.ts";
import { deadline, type Step, type Tuner } from "./tuner.ts";

/** What the tuner needs of a driver. */
type Driver = {
  readonly usb: USBDevice;
  setSampleRate(fs: number): Promise<void>;
  start(): Promise<void>;
  stop(): Promise<void>;
  read(n: number, seen?: (raw: DataView) => void): Promise<Float32Array>;
  convert(raw: DataView): Float32Array;
  close(): Promise<void>;
};

export type FloatRadio = {
  name: string;
  detail: string;
  range: Range;
  driver: Driver;
  /** The sweep's rate, and its FFT's bins at most this wide, Hz. */
  sweepFs: number;
  fineHz: number;
  /** IQ samples dropped after a pause or a retune (the old frequency, the PLL settling), and read for a step. */
  settle: number;
  block: number;
  /** The radio's own rate to make `fs` from. */
  rateFor(fs: number): number;
  setGain(db: number): Promise<void>;
  /** Tunes near `hz`, returns the centre the samples really have. */
  tune(hz: number): Promise<number>;
  /** How loud a transfer is as the radio's converter saw it. */
  level(raw: DataView): Level;
  /** Its bias tee, if it has one: a single request, which the firmware takes between any others. */
  antennaPower?(on: boolean): Promise<void>;
};

const PROBE_S = 0.03;
/** Floats a filter's memory reaches into its output, and more: about 50 samples at any pair of rates. */
const FILTER_TAIL = 2 * 128;
/** A band quieter than half a step of 16 bits is taken for that loud: there is nothing in it to bring up. */
const QUIETEST = 1 / 65_536;

/** What was on the air during the probe may take this much of the scale: it may come back 6 dB louder. */
const BURST_PEAK = 0.5;

/** The share of the power in `iq` (at `fs`) that is noise all over the band, by its median bin: a signal fills few of
 *  them, however strong it is and however long it lasts. */
function noiseShare(iq: Float32Array, fs: number): number {
  const n = 256;
  const asm = new RtlSweep(0, fs, fs / n, n);
  asm.push_f32(iq, fs / 2, fs);
  const power = Array.from(asm.take_row()).filter(Number.isFinite).map((db) => 10 ** (db / 10)).sort((a, b) => a - b);
  asm.free();
  return Math.min(1, (power[power.length >> 1] * power.length) / power.reduce((s, p) => s + p, 0));
}

/** The level of several transfers together. */
class Loudness {
  private power = 0;
  private clip = 0;
  private bytes = 0;

  add(raw: DataView, { rms, clip }: Level) {
    this.power += rms * rms * raw.byteLength;
    this.clip += clip * raw.byteLength;
    this.bytes += raw.byteLength;
  }

  level(): Level {
    const n = Math.max(1, this.bytes);
    return { rms: Math.sqrt(this.power / n), clip: this.clip / n };
  }
}

export class FloatTuner implements Tuner {
  readonly name: string;
  readonly detail: string;
  readonly range: Range;
  readonly fft: number;
  private readonly radio: FloatRadio;
  /** The radio's own rate, and the stream's. */
  private fs = 0;
  private rate = 0;
  private resampler: Resampler | null = null;
  private gain = 0;
  /** What the last probe found in the band asked for: its RMS, its noise's and its loudest sample (1 is full scale), and
   *  the gain it ran at. */
  private inside = { rms: 1, noise: 1, peak: 1, gain: Number.NaN };
  private scale = 1;
  /** Floats of the stream still to drop. */
  private skip = 0;
  /** The stream so far, before any filter. */
  private streamed = new Loudness();
  private peak = 0;

  readonly setAntennaPower?: (on: boolean) => Promise<void>;

  constructor(radio: FloatRadio) {
    this.radio = radio;
    const power = radio.antennaPower;
    if (power) this.setAntennaPower = (on) => deadline(power(on));
    this.name = radio.name;
    this.detail = radio.detail;
    this.range = radio.range;
    // the smallest power of two with bins that fine, and at least 256 points, like the RTL-SDR
    let n = 256;
    while (radio.sweepFs / n > radio.fineHz) n *= 2;
    this.fft = n;
  }

  private async run(fs: number) {
    const { driver } = this.radio;
    await deadline(driver.stop());
    await deadline(driver.setSampleRate(fs));
    await deadline(driver.start());
    this.fs = fs;
  }

  async startSweep(): Promise<number> {
    await this.run(this.radio.sweepFs);
    return this.fs;
  }

  async setRate(fs: number) {
    await this.run(this.radio.rateFor(fs));
    this.resampler?.free();
    this.resampler = new Resampler(this.fs, fs);
    this.rate = fs;
    this.inside.gain = Number.NaN;
  }

  async setGain(db: number) {
    await deadline(this.radio.setGain(db));
    this.gain = db;
  }

  async tune(hz: number): Promise<number> {
    this.inside.gain = Number.NaN;
    return deadline(this.radio.tune(hz));
  }

  /** `n` samples of where it is tuned now, and how loud they were. */
  private async fresh(n: number): Promise<{ iq: Float32Array; level: Level }> {
    const { driver } = this.radio;
    await deadline(driver.read(this.radio.settle));
    const loud = new Loudness();
    const iq = await deadline(driver.read(n, (raw) => loud.add(raw, this.radio.level(raw))));
    return { iq, level: loud.level() };
  }

  async readStep(): Promise<Step> {
    const { iq, level } = await this.fresh(this.radio.block);
    return { iq, bytes: iq.byteLength / 2, level }; // over USB: 16 bits a real sample (Airspy) or an I or Q (HF+)
  }

  async flush() {
    this.skip = 2 * this.radio.settle;
    this.streamed = new Loudness();
    this.peak = 0;
  }

  async probe(): Promise<Level> {
    const { iq, level } = await this.fresh(Math.round(this.fs * PROBE_S));
    // the band asked for alone: a strong station beside it is in the converter's level, not in the stream. It begins
    // with what the filter holds of the probe before, louder if the gain has just gone down.
    const band = this.resampler ? this.resampler.push_f32(iq).subarray(FILTER_TAIL) : iq;
    let sum = 0;
    let peak = 0;
    for (let i = 0; i < band.length; i++) {
      sum += band[i] * band[i];
      peak = Math.max(peak, Math.abs(band[i]));
    }
    const rms = Math.sqrt(sum / Math.max(1, band.length));
    this.inside = { rms, noise: rms * Math.sqrt(noiseShare(band, this.rate)), peak, gain: this.gain };
    return level;
  }

  async fit(target: number, bursts: boolean) {
    if (this.inside.gain !== this.gain) await this.probe();
    const { rms, noise, peak } = this.inside;
    this.scale = target / 127.5 / Math.max(bursts ? noise : rms, QUIETEST);
    if (bursts) this.scale = Math.min(this.scale, BURST_PEAK / Math.max(peak, QUIETEST));
  }

  get scaledDb(): number {
    return 20 * Math.log10(this.scale);
  }

  convert(raw: DataView): Uint8Array {
    let iq = this.radio.driver.convert(raw);
    if (this.skip > 0) {
      const k = Math.min(this.skip, iq.length);
      iq = iq.subarray(k);
      this.skip -= k;
    } else this.streamed.add(raw, this.radio.level(raw));
    for (let i = 0; i < iq.length; i++) this.peak = Math.max(this.peak, Math.abs(iq[i]));
    return iq.length && this.resampler ? this.resampler.push(iq, this.scale) : new Uint8Array(0);
  }

  clipped(): number {
    return this.streamed.level().clip;
  }

  overDb(): number {
    return 20 * Math.log10(Math.max(this.peak * this.scale, 1));
  }

  async close() {
    this.resampler?.free();
    this.resampler = null;
    const { driver } = this.radio;
    // closing the device ends what a radio that no longer answers keeps waiting
    await deadline(driver.close()).catch(() => driver.usb.close());
  }
}
