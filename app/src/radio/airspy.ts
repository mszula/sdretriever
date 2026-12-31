// Airspy R2, Airspy Mini and HydraSDR RFOne over WebUSB: the vendor requests of libairspy (airspyone_host), bulk IN from
// endpoint 1. The RFOne descends from the R2 and differs in little: its USB id, its rates and an 8-byte frequency (facts
// from its firmware, github.com/hydrasdr/rfone_fw). Its request 0, which an Airspy does not have, resets it.
// The radio sends real 12-bit samples at twice the IQ rate; IqConverter turns them into IQ the way libairspy does
// (DC removal, a shift by fs/4 and a half-band filter). Works in a window, a worker and Node, hence no imports besides
// the declaration's.
// Request numbers and gain tables after libairspy: BSD-3-Clause, (c) 2013 Michael Ossmann, (c) 2012 Jared Boone,
// (c) 2014 Youssef Touil, Benjamin Vernoux, (c) 2015 Ian Gilmour. The IQ converter and its filter are MIT, (c) 2014
// Youssef Touil: ported from the 2018 version of iqconverter_float.c (commit 871fcdc), because later ones are
// licensed for use with Airspy software only. Do not update them from upstream. Full texts: THIRD-PARTY-NOTICES.md.
import { BY_CONVERTER, SOFTWARE_SWEEP, type RadioSpec } from "./spec.ts";

export const AIRSPY_USB_FILTERS: USBDeviceFilter[] = [
  { vendorId: 0x1d50, productId: 0x60a1 }, // Airspy R2, Airspy Mini
];
const HYDRASDR_VENDOR = 0x38af;
/** In the product string and the firmware's version of every HydraSDR. */
const HYDRASDR_NAME = /hydrasdr/i;

export const AIRSPY: RadioSpec = {
  name: "Airspy",
  usb: AIRSPY_USB_FILTERS,
  // what an R2 at 2.5 MS/s and a Mini at 3 MS/s can both do: the same as an RTL-SDR
  features: new Set(["listen", "capture", "record", "track", "sense", "aprs", "dmr", "sonde", "vdl2", "acars", "ais", "dsc", "sarsat", "trails", "hydrogen", "galileo", "meteor", "geosat", "sstv", "safetynet", "aero", "picture", "dvbs"]),
  sweep: SOFTWARE_SWEEP,
  capture: {
    // 2.28 MS/s (5 × 456 kHz, so FM decimates evenly)
    narrow: { sampleRate: 2_280_000, seconds: 1.5, span: 1.2e6 },
    gsmSpan: 1.0e6,
    wide: false,
    inSession: true,
  },
  maxRecordFs: 2.5e6,
  clockSpurs: false,
  // 4.5 V, up to 50 mA (setRfBias)
  antennaPower: { volts: 4.5 },
  shortWaves: BY_CONVERTER,
};

export const HYDRASDR: RadioSpec = {
  ...AIRSPY,
  name: "HydraSDR",
  // before firmware 1.0.2 it had Airspy's id
  usb: [{ vendorId: HYDRASDR_VENDOR, productId: 0x0001 }, ...AIRSPY_USB_FILTERS],
  product: HYDRASDR_NAME,
  // 4.5 V, up to 300 mA, on ANT only (setRfBias)
  antennaPower: { volts: 4.5 },
  shortWaves: BY_CONVERTER,
};

const REQUEST = {
  receiverMode: 1,
  boardIdRead: 9,
  versionStringRead: 10,
  setSampleRate: 12,
  setFreq: 13,
  setLnaGain: 14,
  setMixerGain: 15,
  setVgaGain: 16,
  setLnaAgc: 17,
  setMixerAgc: 18,
  setRfBias: 20,
  gpioWrite: 21,
  getSampleRates: 25,
  setPacking: 26,
} as const;

/** The GPIO that switches the bias tee: port 1, pin 13 (as libairspy's airspy_set_rf_bias). */
const RF_BIAS_GPIO = (1 << 5) | 13;

const MODE = { off: 0, receive: 1 } as const;
const ENDPOINT = 1;
const TRANSFER_SIZE = 262_144; // as libairspy without packing: 65536 IQ samples
/** The lowest the tuner's synthesiser goes: its oscillator's 1.77 GHz, divided by 64 (r820t_set_pll in Airspy's firmware,
 *  r82x_set_pll in HydraSDR's). It runs half the IQ rate above the centre. */
const LOWEST_LO_HZ = 1.77e9 / 64;

/** Linearity gain steps 0–21 (libairspy's tables, read from the top). */
const LINEARITY = {
  vga: [13, 12, 11, 11, 11, 11, 11, 10, 10, 10, 10, 10, 10, 10, 10, 10, 9, 8, 7, 6, 5, 4],
  mixer: [12, 12, 11, 9, 8, 7, 6, 6, 5, 0, 0, 1, 0, 0, 2, 2, 1, 1, 1, 1, 0, 0],
  lna: [14, 14, 14, 13, 12, 10, 9, 9, 8, 9, 8, 6, 5, 3, 1, 0, 0, 0, 0, 0, 0, 0],
} as const;
export const AIRSPY_GAIN_STEPS = LINEARITY.vga.length;
/** IF gain with the LNA and mixer on automatic, as airspy_rx starts. */
const AGC_VGA = 5;

/** The 47-tap half-band filter libairspy converts with (HB_KERNEL_FLOAT): every other tap is 0, the centre 0.5. */
const HALF_BAND = [
  -0.00099860627294751, 0, 0.001695637278417295, 0, -0.003054430179754289, 0, 0.005055504379767936, 0,
  -0.007901319195893647, 0, 0.011873357051047719, 0, -0.017411159379930066, 0, 0.025304817427568772, 0,
  -0.037225225204559217, 0, 0.057533286997004301, 0, -0.10232746200425935, 0, 0.3170344725089474, 0.5,
  0.3170344725089474, 0, -0.10232746200425935, 0, 0.057533286997004301, 0, -0.037225225204559217, 0,
  0.025304817427568772, 0, -0.017411159379930066, 0, 0.011873357051047719, 0, -0.007901319195893647, 0,
  0.005055504379767936, 0, -0.003054430179754289, 0, 0.001695637278417295, 0, -0.00099860627294751,
];

/** libairspy's iqconverter_float: real samples at 2·fs in, the same buffer read as interleaved IQ at fs out. The
 *  even samples go through the filter's side taps, the odd ones only meet its centre tap, so they are just delayed
 *  to line up. The state carries over between calls, so a stream can come in pieces of any multiple of 4. */
export class IqConverter {
  private avg = 0;
  private readonly taps: Float32Array;
  private readonly centre: number;
  /** The last `taps.length` even samples twice over, so a window of them is always contiguous. */
  private readonly hist: Float32Array;
  private hi = 0;
  private readonly delay: Float32Array;
  private di = 0;

  constructor(kernel: readonly number[] = HALF_BAND) {
    const len = (kernel.length >> 1) + 1;
    this.taps = Float32Array.from({ length: len }, (_, i) => kernel[2 * i]);
    this.centre = kernel[kernel.length >> 1];
    this.hist = new Float32Array(2 * len);
    this.delay = new Float32Array(len >> 1);
  }

  reset() {
    this.avg = 0;
    this.hi = 0;
    this.di = 0;
    this.hist.fill(0);
    this.delay.fill(0);
  }

  /** Converts `x[0..len)` in place; `len` a multiple of 4. */
  process(x: Float32Array, len = x.length) {
    // DC removal: a running average 1/100 deep
    let avg = this.avg;
    for (let i = 0; i < len; i++) {
      x[i] -= avg;
      avg += 0.01 * x[i];
    }
    this.avg = avg;
    // fs/4 shift: × (-1, -j, 1, j), the odd samples scaled by the centre tap now
    const c = this.centre;
    for (let j = 0; j < len; j += 4) {
      x[j] = -x[j];
      x[j + 1] = -x[j + 1] * c;
      x[j + 3] = x[j + 3] * c;
    }
    // even samples through the side taps
    const { taps, hist } = this;
    const n = taps.length;
    let p = this.hi;
    for (let i = 0; i < len; i += 2) {
      p = p === 0 ? n - 1 : p - 1;
      hist[p] = hist[p + n] = x[i];
      let acc = 0;
      for (let k = 0; k < n; k++) acc += taps[k] * hist[p + k];
      x[i] = acc;
    }
    this.hi = p;
    // odd samples delayed by half the filter
    const d = this.delay;
    let q = this.di;
    for (let i = 1; i < len; i += 2) {
      const v = d[q];
      d[q] = x[i];
      x[i] = v;
      if (++q >= d.length) q = 0;
    }
    this.di = q;
  }
}

/** Raw transfer (12-bit samples in 16-bit words, offset 2048) to floats in [-1, 1), as convert_samples_float. */
export function rawToFloat(raw: DataView, out: Float32Array, at = 0): number {
  const n = Math.min(raw.byteLength >> 1, out.length - at);
  for (let i = 0; i < n; i++) out[at + i] = ((raw.getUint16(2 * i, true) & 0xfff) - 2048) / 2048;
  return n;
}

/** How loud a raw transfer is as the ADC saw it: the RMS on the scale of 8-bit samples (127.5 is full scale), and the
 *  share of samples at either end. */
export function rawLevel(raw: DataView): { rms: number; clip: number } {
  const n = raw.byteLength >> 1;
  let sum = 0;
  let clip = 0;
  for (let i = 0; i < n; i++) {
    const v = raw.getUint16(2 * i, true) & 0xfff;
    sum += (v - 2048) ** 2;
    if (v === 0 || v === 0xfff) clip++;
  }
  return { rms: (Math.sqrt(sum / Math.max(1, n)) * 127.5) / 2048, clip: clip / Math.max(1, n) };
}

export class Airspy {
  readonly usb: USBDevice;
  /** IQ sample rates the firmware offers, fastest first (R2: 10 and 2.5 MS/s, Mini: 6 and 3, RFOne: 10, 5 and 2.5). */
  sampleRates: number[] = [];
  sampleRate = 0;
  /** The firmware's version string. */
  firmware = "";
  private readonly cnv = new IqConverter();
  private receiving = false;

  private constructor(usb: USBDevice) {
    this.usb = usb;
  }

  static async open(usb: USBDevice): Promise<Airspy> {
    if (!usb.opened) await usb.open();
    if (usb.configuration?.configurationValue !== 1) await usb.selectConfiguration(1);
    await usb.claimInterface(0);
    const a = new Airspy(usb);
    await a.setMode(MODE.off);
    a.sampleRates = await a.readSampleRates();
    await a.in(REQUEST.setPacking, 1, 0, 0); // 16-bit words: simpler to read
    a.firmware = await a.readFirmware().catch(() => "");
    return a;
  }

  get serial(): string {
    return this.usb.serialNumber ?? "";
  }

  /** An early one has Airspy's USB id, and only its strings tell. */
  private get hydra(): boolean {
    return this.usb.vendorId === HYDRASDR_VENDOR || HYDRASDR_NAME.test(`${this.usb.productName} ${this.firmware}`);
  }

  /** What it is called in errors. */
  private get maker(): string {
    return this.hydra ? HYDRASDR.name : AIRSPY.name;
  }

  /** "HydraSDR RFOne", or "Airspy Mini" or "Airspy R2" from the USB product name or else from the sample rates. */
  get model(): string {
    if (this.hydra) return "HydraSDR RFOne";
    const p = (this.usb.productName ?? "").toLowerCase();
    if (p.includes("mini") || this.sampleRates.includes(6_000_000)) return "Airspy Mini";
    return "Airspy R2";
  }

  private async out(request: number, value = 0, index = 0, data?: Uint8Array<ArrayBuffer>): Promise<void> {
    const r = await this.usb.controlTransferOut(
      { requestType: "vendor", recipient: "device", request, value, index },
      data ?? new Uint8Array(0),
    );
    if (r.status !== "ok") throw new Error(`${this.maker}: request ${request} returned ${r.status}`);
  }

  private async in(request: number, length: number, value = 0, index = 0): Promise<DataView> {
    const r = await this.usb.controlTransferIn({ requestType: "vendor", recipient: "device", request, value, index }, length);
    if (r.status !== "ok" || !r.data) throw new Error(`${this.maker}: read ${request} returned ${r.status}`);
    return r.data;
  }

  private async readSampleRates(): Promise<number[]> {
    try {
      const count = (await this.in(REQUEST.getSampleRates, 4, 0, 0)).getUint32(0, true);
      if (count > 0 && count < 16) {
        const d = await this.in(REQUEST.getSampleRates, 4 * count, 0, count);
        const rates = Array.from({ length: Math.min(count, d.byteLength >> 2) }, (_, i) => d.getUint32(4 * i, true));
        if (rates.every((r) => r >= 1e6)) return rates;
      }
    } catch {
      // old firmware: the two rates libairspy falls back to
    }
    return [10_000_000, 2_500_000];
  }

  private async readFirmware(): Promise<string> {
    const d = await this.in(REQUEST.versionStringRead, 127);
    return new TextDecoder().decode(new Uint8Array(d.buffer, d.byteOffset, d.byteLength)).replace(/\0.*$/s, "");
  }

  async setMode(mode: number): Promise<void> {
    await this.out(REQUEST.receiverMode, mode);
  }

  /** One of `sampleRates` (IQ samples a second); the firmware takes its index. */
  async setSampleRate(rate: number): Promise<void> {
    const i = this.sampleRates.indexOf(rate);
    if (i < 0) throw new Error(`${this.maker}: no ${rate / 1e6} MS/s (it offers ${this.sampleRates.map((r) => r / 1e6).join(", ")})`);
    await this.usb.clearHalt("in", ENDPOINT).catch(() => {});
    await this.in(REQUEST.setSampleRate, 1, 0, i);
    this.sampleRate = rate;
  }

  /** Centres the IQ stream on `hz` or as near as the tuner gets, up to 1800 MHz; returns where. Asked for less than its
   *  synthesiser can do at this rate (26.4 MHz at 2.5 MS/s, 22.7 at 10) the firmware would say yes and stay elsewhere. */
  async setFrequency(hz: number): Promise<number> {
    const centre = Math.max(Math.round(hz), Math.ceil(LOWEST_LO_HZ - this.sampleRate / 2));
    const b = new Uint8Array(this.hydra ? 8 : 4);
    new DataView(b.buffer).setUint32(0, centre, true);
    await this.out(REQUEST.setFreq, 0, 0, b);
    return centre;
  }

  /** A linearity gain step (0–21, libairspy's airspy_set_linearity_gain), or null for the LNA and mixer on AGC. */
  async setGain(step: number | null): Promise<void> {
    if (step === null) {
      await this.in(REQUEST.setLnaAgc, 1, 0, 1);
      await this.in(REQUEST.setMixerAgc, 1, 0, 1);
      await this.in(REQUEST.setVgaGain, 1, 0, AGC_VGA);
      return;
    }
    const i = AIRSPY_GAIN_STEPS - 1 - Math.max(0, Math.min(AIRSPY_GAIN_STEPS - 1, Math.round(step)));
    await this.in(REQUEST.setMixerAgc, 1, 0, 0);
    await this.in(REQUEST.setLnaAgc, 1, 0, 0);
    await this.in(REQUEST.setVgaGain, 1, 0, LINEARITY.vga[i]);
    await this.in(REQUEST.setMixerGain, 1, 0, LINEARITY.mixer[i]);
    await this.in(REQUEST.setLnaGain, 1, 0, LINEARITY.lna[i]);
  }

  /** DC on the antenna socket (the bias tee), a pin the firmware keeps as set. On an Airspy a GPIO write, as libairspy's
   *  airspy_set_rf_bias; a HydraSDR, also an early one, has a request of its own with on or off in the index, as
   *  libhydrasdr's hydrasdr_set_rf_bias. */
  async setRfBias(on: boolean): Promise<void> {
    if (this.hydra) await this.out(REQUEST.setRfBias, 0, on ? 1 : 0);
    else await this.out(REQUEST.gpioWrite, on ? 1 : 0, RF_BIAS_GPIO);
  }

  /** Starts the stream (as airspy_start_rx: off, clear the endpoint, on). */
  async start(): Promise<void> {
    this.cnv.reset();
    await this.setMode(MODE.off);
    await this.usb.clearHalt("in", ENDPOINT).catch(() => {});
    await this.setMode(MODE.receive);
    this.receiving = true;
  }

  async stop(): Promise<void> {
    if (!this.receiving) return;
    this.receiving = false;
    await this.setMode(MODE.off);
  }

  /** A transfer of the stream as interleaved floats. Every transfer in order: the conversion carries over. */
  convert(raw: DataView): Float32Array {
    const x = new Float32Array((raw.byteLength >> 1) & ~3);
    rawToFloat(raw, x);
    this.cnv.process(x);
    return x;
  }

  /** `n` IQ samples as interleaved floats. While nobody reads, the radio drops what it has, so the first samples
   *  after a pause or a retune may be old: read some and throw them away first. `seen` gets each transfer as it came. */
  async read(n: number, seen?: (raw: DataView) => void): Promise<Float32Array> {
    const out = new Float32Array(2 * n);
    let got = 0; // floats in `out`: real samples in, the same count of IQ halves out
    while (got < out.length) {
      const want = Math.min(TRANSFER_SIZE, Math.ceil(((out.length - got) * 2) / 512) * 512);
      const r = await this.usb.transferIn(ENDPOINT, want);
      if (r.status !== "ok" || !r.data) throw new Error(`${this.maker}: stream returned ${r.status}`);
      seen?.(r.data);
      const iq = this.convert(r.data);
      const take = Math.min(iq.length, out.length - got);
      out.set(iq.subarray(0, take), got);
      got += take;
    }
    return out;
  }

  async close(): Promise<void> {
    await this.stop().catch(() => {});
    await this.usb.releaseInterface(0).catch(() => {});
    await this.usb.close().catch(() => {});
  }
}
