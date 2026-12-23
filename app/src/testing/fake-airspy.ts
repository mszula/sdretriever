// Airspy radios made up for tests, at the level of USB: they understand the requests the drivers send, sample a
// made-up band at the rates their firmware lists, in its format, and go on giving samples from before for a while
// after a retune or another gain, as buffered ones are.
import { FakeUsb, noise } from "./fake-usb.ts";
import type { VirtualTime } from "./virtual-time.ts";

/** What is on the air: IQ around `hz`, over and over (1 is full scale at a gain of 30 dB). Its rate is its own, several
 *  times what the signal is wide: the radio samples what lies on the lines between its samples. */
export type OnAir = { hz: number; fs: number; iq: Float32Array };
type Place = { hz: number; gain: number };

/** `cs8` around `hz`. */
export function aired(hz: number, fs: number, cs8: Uint8Array, level: number): OnAir {
  const iq = new Float32Array(cs8.length);
  for (let i = 0; i < iq.length; i++) iq[i] = (((cs8[i] << 24) >> 24) / 127) * level;
  return { hz, fs, iq };
}

abstract class FakeAirspyRadio extends FakeUsb {
  onAir: OnAir[] = [];
  /** Steady carriers, for the sweep: amplitude 1 is full scale at 30 dB. */
  carriers: { hz: number; amp: number }[] = [];
  noiseRms = 0.005;
  /** Bytes that come from before a change. */
  held = 0;
  /** Where it was tuned, in order. */
  tunings: number[] = [];
  readonly rates: number[];
  protected receiving = false;
  protected rate = 0;
  protected now: Place = { hz: 0, gain: 30 };
  private before: Place = { hz: 0, gain: 30 };
  private stale = 0;
  private n = 0;

  constructor(clock: VirtualTime, rates: number[]) {
    super(clock);
    this.rates = rates;
    this.rate = rates[0];
  }

  get gain(): number {
    return this.now.gain;
  }

  get sampleRate(): number {
    return this.rate;
  }

  protected change(p: Partial<Place>) {
    if (!this.stale) this.before = this.now;
    this.now = { ...this.now, ...p };
    this.stale = this.held;
  }

  protected bytesPerMs(): number {
    return this.receiving ? (this.rate * 4) / 1000 : 0;
  }

  /** `count` samples at `fs` of what is around `hz`, the first the `n`th since the radio was made. */
  private band(n: number, count: number, fs: number, { hz, gain }: Place, out: Float32Array, at: number) {
    const amp = 10 ** ((gain - 30) / 20);
    for (let k = 0; k < 2 * count; k++) out[at + k] = noise(2 * n + k) * this.noiseRms * amp * Math.SQRT1_2;
    const add = (offset: number, iq: Float32Array, own: number) => {
      const w = (2 * Math.PI * offset) / fs;
      const [dc, ds] = [Math.cos(w), Math.sin(w)];
      const a = 2 * Math.PI * (((offset / fs) * n) % 1);
      let [c, s] = [Math.cos(a) * amp, Math.sin(a) * amp];
      const len = iq.length / 2;
      const step = own / fs;
      let t = (n * step) % len;
      for (let k = 0; k < count; k++) {
        const j = Math.floor(t);
        const u = t - j;
        const l = j + 1 < len ? j + 1 : 0;
        const re = iq[2 * j] * (1 - u) + iq[2 * l] * u;
        const im = iq[2 * j + 1] * (1 - u) + iq[2 * l + 1] * u;
        out[at + 2 * k] += re * c - im * s;
        out[at + 2 * k + 1] += re * s + im * c;
        [c, s] = [c * dc - s * ds, c * ds + s * dc];
        t += step;
        if (t >= len) t -= len;
      }
    };
    const near = (x: { hz: number }) => Math.abs(x.hz - hz) < this.rate / 2;
    for (const x of this.onAir) if (near(x)) add(x.hz - hz, x.iq, x.fs);
    for (const x of this.carriers) if (near(x)) add(x.hz - hz, Float32Array.of(x.amp, 0), 1);
  }

  /** The next `count` samples at `fs`, `size` bytes each. What nobody was there to read is lost. */
  protected next(count: number, fs: number, size: number): { iq: Float32Array; first: number } {
    const due = Math.round((this.clock.now / 1000) * fs) - count;
    if (Math.abs(due - this.n) > 16) this.n = Math.max(0, due);
    const iq = new Float32Array(2 * count);
    const old = Math.min(count, Math.round(this.stale / size));
    this.stale = Math.max(0, this.stale - count * size);
    const first = this.n;
    this.band(first, old, fs, this.before, iq, 0);
    this.band(first + old, count - old, fs, this.now, iq, 2 * old);
    this.n += count;
    return { iq, first };
  }
}

const u32 = (...v: number[]) => new Uint8Array(new Uint32Array(v).buffer);

const AIRSPY = { vendorId: 0x1d50, productId: 0x60a1 };
const RFONE = { rates: [10_000_000, 5_000_000, 2_500_000], firmware: "HydraSDR RFOne made up", hydra: true };
const MODELS = {
  R2: { ...AIRSPY, productName: "AIRSPY", rates: [10_000_000, 2_500_000], firmware: "AirSpy made up", hydra: false },
  Mini: { ...AIRSPY, productName: "AIRSPY MINI", rates: [6_000_000, 3_000_000], firmware: "AirSpy made up", hydra: false },
  RFOne: { ...RFONE, vendorId: 0x38af, productId: 0x0001, productName: "HydraSDR RFOne" },
  /** As its first firmware (1.0.0-rc2) made it. */
  "early RFOne": { ...RFONE, ...AIRSPY, productName: "HYDRASDR" },
};

/** Airspy R2 or Mini, or a HydraSDR RFOne: real 12-bit samples at twice the IQ rate, the band around a quarter of theirs,
 *  upside down. It stalls what their firmware does (airspy_usb_req.c, usb_req.c). */
export class FakeAirspy extends FakeAirspyRadio {
  private readonly regs = { vga: 0, mixer: 0, lna: 0 };
  private readonly model: (typeof MODELS)[keyof typeof MODELS];
  /** DC on the antenna socket (ANT on a HydraSDR): GPIO port 1, pin 13, which a HydraSDR also sets by its request 20. */
  biasTee = false;
  /** Every value written to it. */
  readonly biasTeeWrites: boolean[] = [];

  constructor(clock: VirtualTime, name: keyof typeof MODELS) {
    const model = MODELS[name];
    super(clock, model.rates);
    this.model = model;
    this.vendorId = model.vendorId;
    this.productId = model.productId;
    this.productName = model.productName;
    this.held = 200_000; // less than the 262144 the app drops
  }

  protected control({ request, value, index }: USBControlTransferParameters, out: Uint8Array | null, length: number): Uint8Array | null {
    const { hydra } = this.model;
    if (request === 0 && hydra) throw new DOMException("It has reset itself.", "NotFoundError");
    if (request === 0 || request > (hydra ? 28 : 27)) return null;
    if (request === 1) {
      if (value > 1) return null;
      this.receiving = value === 1;
      this.pump();
    } else if (request === 13 && out) {
      // what either does with another length is not known: here it is refused
      if (out.length !== (hydra ? 8 : 4)) return null;
      const hz = new DataView(out.buffer).getUint32(0, true) + (hydra ? new DataView(out.buffer).getUint32(4, true) * 2 ** 32 : 0);
      this.tunings.push(hz);
      // half the rate above it the synthesiser has to run at 1.77 GHz / 64 or more: if not, it stays, and no error comes
      if (hz + this.rate / 2 >= 27_656_250) this.change({ hz });
    } else if (request === 12) {
      if (index >= this.rates.length) return null;
      this.rate = this.rates[index];
    } else if (request === 26 || request === 28) return index > 2 ? null : Uint8Array.of(1);
    else if (request >= 14 && request <= 16) {
      this.regs[request === 14 ? "lna" : request === 15 ? "mixer" : "vga"] = index;
      // steps as uneven as a real tuner's
      this.change({ gain: this.regs.vga * 1.1 + this.regs.mixer * 1.1 + this.regs.lna * 1.5 });
    } else if (request === 21 && index === ((1 << 5) | 13)) this.biasTeeWrites.push((this.biasTee = value === 1));
    else if (request === 20 && hydra) this.biasTeeWrites.push((this.biasTee = index === 1));
    else if (request === 25) return index === 0 ? u32(this.rates.length) : u32(...this.rates);
    else if (request === 10) return new TextEncoder().encode(`${this.model.firmware}\0`);
    return new Uint8Array(length);
  }

  protected samples(length: number): Uint8Array {
    const n = length / 2;
    const { iq, first } = this.next(n, 2 * this.rate, 2);
    const words = new Uint16Array(n);
    for (let k = 0; k < n; k++) {
      // I·cos(πn/2) + Q·sin(πn/2)
      const p = (first + k) & 3;
      const v = p === 0 ? iq[2 * k] : p === 1 ? iq[2 * k + 1] : p === 2 ? -iq[2 * k] : -iq[2 * k + 1];
      words[k] = Math.max(0, Math.min(4095, Math.round(v * 2048 + 2048)));
    }
    return new Uint8Array(words.buffer);
  }
}

/** Airspy HF+: 16-bit pairs, Q before I. The lower half of its rates is low-IF, the others have a DC spike. */
export class FakeAirspyHf extends FakeAirspyRadio {
  private lowIf: boolean[];

  constructor(clock: VirtualTime, rates = [912_000, 768_000, 456_000, 384_000, 256_000, 192_000]) {
    super(clock, rates);
    this.lowIf = rates.map((r) => r < 500_000);
    this.vendorId = 0x03eb;
    this.productId = 0x800c;
    this.productName = "AIRSPY HF+ Discovery";
    this.held = 50_000; // less than the 65536 the app drops
    this.now.gain = 30;
  }

  protected control({ request, value, index }: USBControlTransferParameters, out: Uint8Array | null, length: number): Uint8Array {
    if (request === 1) {
      this.receiving = value === 1;
      this.pump();
    } else if (request === 2 && out) {
      const khz = new DataView(out.buffer).getUint32(0, false);
      this.tunings.push(khz * 1e3);
      this.change({ hz: khz * 1e3 + (1000 * 1e3) / 1024 });
    } else if (request === 4) this.rate = this.rates[index];
    else if (request === 12) this.change({ gain: 30 - 6 * value });
    else if (request === 3) return index === 0 ? u32(this.rates.length) : u32(...this.rates);
    else if (request === 14) return Uint8Array.from(this.lowIf, Number);
    else if (request === 19) return index === 0 ? u32(9) : new Uint8Array(Float32Array.from({ length: 9 }, (_, i) => 6 * i).buffer);
    else if (request === 16) return Uint8Array.of(10, 0x18, 0xfc, 0xff); // the LO is 976.6 Hz above the kHz asked for
    else if (request === 9) return new TextEncoder().encode("HF+ made up\0");
    return new Uint8Array(length);
  }

  protected samples(length: number): Uint8Array {
    const n = length / 4;
    const { iq } = this.next(n, this.rate, 4);
    const dc = this.lowIf[this.rates.indexOf(this.rate)] ? 0 : 0.02;
    const words = new Int16Array(2 * n);
    const word = (v: number) => Math.max(-32768, Math.min(32767, Math.round(v * 32768)));
    for (let k = 0; k < n; k++) {
      words[2 * k] = word(iq[2 * k + 1] + dc);
      words[2 * k + 1] = word(iq[2 * k] + dc);
    }
    return new Uint8Array(words.buffer);
  }
}
