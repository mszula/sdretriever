// An RTL-SDR stick made up for tests, at the level of USB: it understands the registers that set the R820T's
// frequency and gain and the RTL2832U's sample rate, and samples a made-up band at them. Taken out of its mode for
// samples it demodulates DVB-T, if there is a multiplex where it is tuned and it is set up for its width.
import { FakeUsb, noise } from "./fake-usb.ts";
import type { VirtualTime } from "./virtual-time.ts";

const XTAL = 28_800_000;
const IF_HZ = 3_570_000;
const TUNER = 0x34;

/** The tuner answers with its bits in reverse. */
const reversed = (b: number) => {
  let r = 0;
  for (let i = 0; i < 8; i++) if (b & (1 << i)) r |= 0x80 >> i;
  return r;
};

/** A signal at a place in the band: int8 IQ, over and over, heard when the stick is tuned to `centerHz` at `fs`. */
export type OnAir = { centerHz: number; fs: number; cs8: Uint8Array };

/** A DVB-T multiplex: its channel, the TPS (as DvbtSignal has them), its transport stream over and over at `bytesPerMs`. */
export type Multiplex = { centerHz: number; widthHz: number; tps: number[]; stream: Uint8Array; bytesPerMs: number };

export class FakeRtlSdr extends FakeUsb {
  /** RMS of the samples (of 127.5) at a gain of 30 dB. */
  loudness: (hz: number) => number = () => 4;
  onAir: OnAir[] = [];
  multiplex: Multiplex | null = null;
  /** The demodulator's registers as last written, page << 8 | address. */
  readonly demod = new Map<number, number>();
  private streamed = 0;
  private readonly regs = new Uint8Array(32);
  private readonly system = new Map<number, number>();
  private pointer = 0;
  private ratio = [0x0300, 0];
  /** Where the samples were from before the last change of frequency: the first ones after it still are. */
  private was = 0;
  private stale = 0;
  private n = 0;

  constructor(clock: VirtualTime, v4 = false) {
    super(clock);
    this.vendorId = 0x0bda;
    this.productId = 0x2838;
    this.manufacturerName = v4 ? "RTLSDRBlog" : "Realtek";
    this.productName = v4 ? "Blog V4" : "RTL2838UHIDIR";
  }

  get sampleRate(): number {
    return (XTAL * 2 ** 22) / (((this.ratio[0] << 16) | this.ratio[1]) || 1);
  }

  /** dB, as the driver splits it over the LNA (2.3 dB a step) and the mixer (1.2 dB). */
  get gain(): number {
    return (this.regs[0x05] & 15) * 2.3 + (this.regs[0x07] & 15) * 1.2;
  }

  /** The RTL2832U's GPIO outputs: bit 0 is the bias tee, bit 5 a Blog V4's upconverter. */
  get gpio(): number {
    return this.system.get(0x3001) ?? 0;
  }

  /** It takes the antenna straight into its converter, on the Q branch. */
  get direct(): boolean {
    return this.demod.get(0x006) === 0x90;
  }

  /** Its own gain after the converter is on. */
  get digitalGain(): boolean {
    return ((this.demod.get(0x019) ?? 0) & 0x20) !== 0;
  }

  /** The intermediate frequency its demodulator is set to. */
  private get ifHz(): number {
    const [a, b, c] = [0x119, 0x11a, 0x11b].map((r) => this.demod.get(r) ?? 0);
    return ((2 ** 22 - (((a << 16) | (b << 8) | c) & 0x3fffff)) * XTAL) / 2 ** 22;
  }

  get frequency(): number {
    if (this.direct) return this.ifHz;
    const word = this.regs[0x14];
    const n = (word & 0x3f) * 4 + (word >> 6) + 13 + ((this.regs[0x16] << 8) | this.regs[0x15]) / 65_536;
    return (2 * XTAL * n) / 2 ** ((this.regs[0x10] >> 5) + 1) - IF_HZ;
  }

  /** Set up to demodulate, not to pass samples on. */
  private get receiving(): boolean {
    return this.demod.get(0x019) === 0x20;
  }

  /** It decodes the multiplex: tuned to it with the intermediate frequency of the width, sampling at the channel's rate. */
  private get locked(): boolean {
    const m = this.multiplex;
    if (!m || !this.receiving) return false;
    const field = (reg: number, n: number) => Array.from({ length: n }, (_, i) => this.demod.get(reg + i) ?? 0).reduce((v, b) => v * 256 + b, 0);
    const { ifHz } = this;
    const rate = (XTAL * 7 * 2 ** 22) / ((field(0x19f, 4) >>> 2) & 0x3ffffff);
    return Math.abs(this.frequency + IF_HZ - ifHz - m.centerHz) < 5e3 && Math.abs(rate / 8 - m.widthHz) < 1;
  }

  /** What the demodulator says of its state, over what was written. */
  private status(reg: number): number | undefined {
    const m = this.multiplex;
    if (!m || !this.locked) return reg === 0x351 ? 2 << 3 : undefined;
    const [constellation, hierarchy, hp, lp, guard, mode] = m.tps;
    // the last two: noise 22.2 dB under a signal in 64-QAM
    return { 0x351: (11 << 3) | (mode << 2) | guard, 0x33c: (hierarchy << 4) | (constellation << 2), 0x33d: (hp << 3) | lp, 0x40c: 0x03, 0x40d: 0xf2 }[reg];
  }

  protected control(setup: USBControlTransferParameters, out: Uint8Array | null, length: number): Uint8Array {
    const { value, index } = setup;
    if (out) {
      if (index === 0x610 && value === TUNER) {
        this.pointer = out[0];
        if (out.length > 1) this.write(out);
      } else if (index === 0x11 && value >> 8 === 0x9f) this.ratio[0] = (out[0] << 8) | out[1];
      else if (index === 0x11 && value >> 8 === 0xa1) this.ratio[1] = (out[0] << 8) | out[1];
      else if (index === 0x210) this.system.set(value, out[0]);
      if (index >> 4 === 1 && (value & 0xff) === 0x20) out.forEach((b, i) => this.demod.set(((index & 15) << 8) | ((value >> 8) + i), b));
      return out;
    }
    const b = new Uint8Array(length);
    if (index === 0x600 && value === TUNER) {
      // its id, the PLL locked, the VCO and the filter calibrated
      const status = [reversed(0x69), 0, 0x40, 0, 0x25];
      for (let i = 0; i < length; i++) b[i] = reversed(status[this.pointer + i] ?? this.regs[this.pointer + i] ?? 0);
    } else if (index === 0x200) b[0] = this.system.get(value) ?? 0;
    else if (index < 5 && (value & 0xff) === 0x20)
      for (let i = 0; i < length; i++) {
        const reg = (index << 8) | ((value >> 8) + i);
        b[i] = this.status(reg) ?? this.demod.get(reg) ?? 0;
      }
    return b;
  }

  private write(out: Uint8Array) {
    const before = this.frequency;
    for (let i = 1; i < out.length; i++) if (out[0] + i - 1 < 32) this.regs[out[0] + i - 1] = out[i];
    if (Math.abs(this.frequency - before) > 1) {
      this.was = before;
      this.stale = 4096;
    }
  }

  protected bytesPerMs(): number {
    if (this.receiving) return this.locked ? this.multiplex!.bytesPerMs : 0;
    return (2 * this.sampleRate) / 1000;
  }

  protected samples(length: number): Uint8Array {
    const b = new Uint8Array(length);
    if (this.receiving) {
      // null: off the air since the transfer began
      const stream = this.multiplex?.stream;
      if (stream) for (let i = 0; i < length; i++) b[i] = stream[this.streamed++ % stream.length];
      return b;
    }
    // without the tuner its gain does nothing
    const amp = 10 ** (this.direct ? (this.digitalGain ? 0.5 : 0) : (this.gain - 30) / 20);
    const { frequency, sampleRate } = this;
    const s = this.onAir.find((x) => Math.abs(x.centerHz - frequency) < 1000 && Math.abs(x.fs - sampleRate) < 100);
    const stale = Math.min(length, this.stale);
    this.stale -= stale;
    const old = this.loudness(this.was) * amp;
    const now = this.loudness(frequency) * amp;
    for (let i = 0; i < length; i++) {
      let v = 127.5 + noise(this.n) * (i < stale ? old : now);
      if (s && i >= stale) v += ((s.cs8[this.n % s.cs8.length] << 24) >> 24) * amp;
      b[i] = Math.max(0, Math.min(255, Math.round(v)));
      this.n++;
    }
    return b;
  }
}
